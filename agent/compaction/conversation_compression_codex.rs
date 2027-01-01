//! Compact only the provider-owned thread. The caller retains its local transcript.
use crate::agent::{
    context_compressor::{
        Clock, ContextCompressor, CooldownStore, SUMMARY_FAILURE_COOLDOWN_SECONDS,
    },
    session_activity::compaction_persists_session_activity,
};
use serde_json::Value;

pub struct Request<'a> {
    pub messages: &'a [Value],
    pub system_message: Option<&'a str>,
    pub task_id: &'a str,
    pub approx_tokens: Option<u64>,
    pub mode: &'a str,
    pub force: bool,
    pub started_at: f64,
    pub attempt_seed: &'a Value,
    pub turn_holder: Option<&'a str>,
}

#[derive(Default)]
pub struct CompactResult {
    pub interrupted: bool,
    pub error: Option<String>,
    pub should_retire: bool,
    pub response: Value,
}

pub struct Attempt<'a> {
    pub status: &'static str,
    pub failure: Option<&'a str>,
    pub method: &'static str,
    pub route: &'static str,
}

pub trait CodexHost: CooldownStore {
    type TransportError;
    fn clock(&self) -> Clock;
    fn active_thread(&self) -> bool;
    fn existing_prompt(&self, supplied: Option<&str>) -> String;
    fn start_heartbeat(&mut self, persist: bool);
    fn stop_heartbeat(&mut self, message: &str);
    fn compact_thread(&mut self) -> Result<CompactResult, Self::TransportError>;
    fn exception_class(error: &Self::TransportError) -> &str;
    fn close_thread(&mut self);
    fn warn(&mut self, message: &str);
    fn record_attempt(&mut self, req: &Request<'_>, attempt: Attempt<'_>);
    fn record_compaction(
        &mut self,
        result: &CompactResult,
        tokens: Option<u64>,
        force: bool,
    ) -> bool;
    fn record_usage(&mut self, result: &CompactResult, messages: &[Value], adjudicate: bool);
    fn reset_read_caches(&mut self, task: &str);
    fn emit_done(&mut self);
}

pub fn compress_context_via_codex_app_server<'a, H: CodexHost>(
    host: &mut H,
    compressor: &mut ContextCompressor,
    req: Request<'a>,
) -> Result<(&'a [Value], String), H::TransportError> {
    let record = |host: &mut H, status, failure: Option<&str>, method| {
        host.record_attempt(
            &req,
            Attempt {
                status,
                failure,
                method,
                route: "codex_app_server",
            },
        );
    };
    let unchanged = |host: &H| (req.messages, host.existing_prompt(req.system_message));
    if !req.force {
        match req.mode.to_ascii_lowercase().as_str() {
            "hermes" | "amateras" => {
                let now = host.clock();
                if compressor
                    .get_active_compression_failure_cooldown(now, true, Some(host))
                    .is_some()
                {
                    record(host, "blocked", Some("blocked:cooldown"), "none");
                    return Ok(unchanged(host));
                }
            }
            mode => {
                let reason = if mode == "off" {
                    "codex_auto_off"
                } else {
                    "codex_auto_native"
                };
                record(host, "skipped", Some(reason), "none");
                return Ok(unchanged(host));
            }
        }
    }
    if !host.active_thread() {
        record(host, "skipped", Some("codex_no_thread"), "none");
        return Ok(unchanged(host));
    }
    let trigger = req.attempt_seed["trigger_source"].as_str();
    host.start_heartbeat(compaction_persists_session_activity(
        trigger,
        req.turn_holder,
    ));
    let result = match host.compact_thread() {
        Ok(result) => result,
        Err(err) => {
            host.stop_heartbeat("context compression failed");
            let failure = format!("exception:{}", H::exception_class(&err));
            record(host, "aborted", Some(&failure), "none");
            return Err(err);
        }
    };
    let failed = result.interrupted || result.error.as_deref().is_some_and(|s| !s.is_empty());
    host.stop_heartbeat(if failed {
        "context compression failed"
    } else {
        "context compression completed"
    });
    if result.should_retire {
        host.close_thread();
    }
    if failed {
        let error = result
            .error
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "compaction interrupted".into());
        host.warn(&format!("⚠ Codex app-server compaction failed: {error}"));
        compressor.record_compression_failure_cooldown(
            host.clock(),
            SUMMARY_FAILURE_COOLDOWN_SECONDS,
            Some(error),
            Some(host),
        );
        record(host, "failed", Some("codex_compaction_failed"), "none");
        return Ok(unchanged(host));
    }
    if host.record_compaction(&result, req.approx_tokens, true) {
        host.record_usage(&result, req.messages, false);
    }
    host.reset_read_caches(req.task_id);
    let output = unchanged(host);
    record(host, "committed", None, "provider");
    host.emit_done();
    Ok(output)
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        remaining_seconds || 0.0,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AttemptSeed {
        trigger_source,
    }
}
