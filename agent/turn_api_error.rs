//! API failure decisions. Recovery and dispatch are explicitly driven by the caller.
use super::{
    error_classifier::{classify_api_error, ClassifiedError},
    turn_retry_state::{RouteAttemptTally, TurnRetryState},
};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiErrorAction {
    Stop,
    Retry,
    Compress,
    RebuildPrimary,
    Fallback,
    Interrupted,
}

pub struct ApiErrorVerdict {
    pub action: ApiErrorAction,
    pub classified: ClassifiedError,
    pub attempts: u64,
}

#[derive(Default, Debug)]
pub struct RetryBudget {
    pub retries: u64,
    pub max_retries: u64,
    pub compression_attempts: u64,
    pub max_compression_attempts: u64,
    pub route_visit: u64,
    pub attempts: RouteAttemptTally,
    pub state: TurnRetryState,
}

pub fn is_local_validation_error(error: &Value) -> bool {
    let kind = error["type"].as_str().unwrap_or_default();
    let text = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let type_error = crate::native::failure::is_a(kind, "TypeError");
    (type_error || crate::native::failure::is_a(kind, "ValueError"))
        && error["provider_stream_parse_error"] != true
        && !super::api_error_summary::is_provider_stream_parse_error(kind, &text)
        && !(type_error && text.contains("nonetype") && text.contains("not iterable"))
}

pub fn rebuild_primary_before_fallback(error: &Value, pending_fallback: bool) -> bool {
    let mut cursor = Some(error);
    while let Some(current) = cursor {
        if matches!(
            current["type"].as_str(),
            Some("ConnectError" | "ConnectTimeout")
        ) {
            return !pending_fallback;
        }
        cursor = current
            .get("cause")
            .filter(|v| !v.is_null())
            .or_else(|| current.get("context"));
    }
    true
}

pub fn rebuild_primary_once(budget: &mut RetryBudget, recover: impl FnOnce() -> bool) -> bool {
    if budget.state.primary_recovery_attempted || !recover() {
        return false;
    }
    budget.state.primary_recovery_attempted = true;
    budget.state.has_retried_429 = false;
    budget.retries = 0;
    true
}

pub fn settle_unrecovered_error(
    error: &Value,
    classification: &ClassifiedError,
    budget: &mut RetryBudget,
    options: &Value,
) -> ApiErrorAction {
    use ApiErrorAction::*;
    if options["interrupted"] == true {
        return Interrupted;
    }
    if is_local_validation_error(error)
        || error["persistent_rejected"] == true
        || options["delivered_partial"] == true
    {
        return Stop;
    }
    if classification.should_compress
        && budget.compression_attempts < budget.max_compression_attempts
    {
        budget.compression_attempts += 1;
        return Compress;
    }
    let fallback = options["pending_fallback"] == true && classification.should_fallback;
    budget.retries = budget.retries.saturating_add(1);
    if classification.retryable && budget.retries < budget.max_retries {
        if classification.status_code == Some(429) {
            budget.state.has_retried_429 = true;
        }
        return Retry;
    }
    if classification.retryable
        && options["can_rebuild_primary"] == true
        && !budget.state.primary_recovery_attempted
        && rebuild_primary_before_fallback(error, fallback)
    {
        return RebuildPrimary;
    }
    if fallback {
        return Fallback;
    }
    Stop
}

pub fn handle_api_error(
    error: &Value,
    options: &Value,
    budget: &mut RetryBudget,
    now: f64,
) -> ApiErrorVerdict {
    let classified = classify_api_error(
        error,
        options["provider"].as_str().unwrap_or_default(),
        options["model"].as_str().unwrap_or_default(),
        now,
    );
    let attempts = budget.attempts.record(budget.route_visit);
    let action = settle_unrecovered_error(error, &classified, budget, options);
    ApiErrorVerdict {
        action,
        classified,
        attempts,
    }
}

use super::{
    error_classifier::FailoverReason,
    retry_utils::{self, provider_body, provider_error_source, provider_headers},
    turn_response_check::TurnReply,
    turn_usage::ResponseUsage,
};
use serde_json::json;

/// A completed call can carry an error instead of an assistant message.
/// Unsent requests and local transport failures remain ordinary Err values.
#[derive(Debug)]
pub enum Attempt {
    Reply(Box<TurnReply>),
    Failed(Box<ProviderFailure>),
}

impl Attempt {
    pub fn from_response(
        response: Value,
        request: &Value,
        options: &Value,
    ) -> Result<Self, String> {
        if let Some(failure) = ProviderFailure::from_response(&response, request, options) {
            return Ok(Self::Failed(Box::new(failure)));
        }
        TurnReply::from_response(response, request, options)
            .map(Box::new)
            .map(Self::Reply)
    }
    pub(crate) fn usage(&self) -> &ResponseUsage {
        match self {
            Self::Reply(reply) => &reply.usage,
            Self::Failed(f) => &f.usage,
        }
    }
}

/// Only normalized decisions cross the provider boundary. Never retain
/// an HTTP body, raw error, credentials or request messages in diagnostics.
#[derive(Debug)]
pub struct ProviderFailure {
    probe_eligible: bool,
    pub(crate) no_fast_capacity: bool,
    pub reason: FailoverReason,
    pub status: Option<u16>,
    pub(crate) usage: ResponseUsage,
    pub(crate) partial: bool,
    pub(crate) connect: bool,
    pub(crate) retry_after: Option<f64>,
    pub(crate) reset_delay: Option<f64>,
    pub(crate) edge: bool,
    pub(crate) coding_overload: bool,
    pub(crate) cancelled: bool,
    pub(crate) repair: super::turn_recovery::RequestEvidence,
}

fn nonempty(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => true,
    }
}

fn explicit_error(response: &Value) -> bool {
    let choice = &response["choices"][0];
    let row = if response.get("choices").is_some() {
        &choice["message"]
    } else {
        response
    };
    let finish = choice["finish_reason"]
        .as_str()
        .or_else(|| row["finish_reason"].as_str());
    if row["finish_reason"] == "interrupted"
        || finish == Some("interrupted")
        || row["display_metadata"]["interrupted"] == true
        || response["_overflow_terminal"] == true
    {
        return false;
    }
    nonempty(&response["error"])
        || response["prompt_blocked"] == true
        || nonempty(&row["error"])
        || nonempty(&response["error_type"])
        || nonempty(&response["error_message"])
        || matches!(response["status"].as_str(), Some("failed" | "cancelled"))
        || matches!(finish, Some("error" | "error_finish"))
        || retry_utils::status_of(response).is_some_and(|s| s >= 400)
}

fn error_object(response: &Value) -> &Value {
    let inner = &response["choices"][0]["message"]["error"];
    if !nonempty(&response["error"]) && nonempty(inner) {
        inner
    } else {
        &response["error"]
    }
}

fn source_of(response: &Value) -> &Value {
    let inner = error_object(response);
    if retry_utils::status_of(response).is_none()
        && response["body"].is_null()
        && response["response"].is_null()
        && inner.is_object()
    {
        let source = provider_error_source(inner, false);
        if retry_utils::status_of(source).is_some()
            || !source["body"].is_null()
            || !source["response"].is_null()
        {
            return source;
        }
    }
    provider_error_source(response, false)
}

pub(crate) fn has_partial(response: &Value) -> bool {
    let produced = |row: &Value| {
        [
            "content",
            "tool_calls",
            "function_call",
            "refusal",
            "text",
            "reasoning",
            "reasoning_content",
            "reasoning_details",
        ]
        .iter()
        .any(|k| nonempty(&row[*k]))
    };
    produced(response)
        || response["choices"].as_array().is_some_and(|rows| {
            rows.iter().any(|choice| {
                produced(choice) || produced(&choice["message"]) || produced(&choice["delta"])
            })
        })
        || response["id"] == super::chat_completion_helpers::PARTIAL_STREAM_STUB_ID
        || response["_partial_stream"] == true
        || nonempty(&response["output_text"])
        || nonempty(&response["output"])
        || response["_clean_eof"] == true
        || nonempty(&response["_dropped_tool_names"])
}

fn status_code(response: &Value, source: &Value, body: &Value) -> Option<u16> {
    retry_utils::status_of(source)
        .or_else(|| retry_utils::status_of(body))
        .or_else(|| retry_utils::status_of(&body["error"]))
        .or_else(|| {
            [
                &body["error"]["code"],
                &body["code"],
                &response["error_type"],
            ]
            .into_iter()
            .find_map(retry_utils::http_status)
        })
}

fn safe_excerpt(raw: &str) -> &str {
    let mut end = raw.len().min(8192);
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

fn classify_body(
    source: &Value,
    response: &Value,
    body: &Value,
    status: Option<u16>,
    options: &Value,
    now: f64,
) -> ClassifiedError {
    let inner = if body["error"].is_object() {
        &body["error"]
    } else if error_object(response).is_object() && std::ptr::eq(source, response) {
        error_object(response)
    } else {
        body
    };
    let message = [
        &inner["message"],
        &body["message"],
        &body["detail"],
        &body["error"],
        body,
        &source["message"],
        &response["error_message"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find(|s| !s.trim().is_empty())
    .unwrap_or_default();
    let code = [
        &inner["code"],
        &inner["type"],
        &body["code"],
        &response["error_type"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find(|s| !s.is_empty())
    .unwrap_or_default();
    let mut normalized = json!({
        "status_code":status,"message":safe_excerpt(message),"type":source["type"].as_str().map(safe_excerpt),
        "body":{"error":{"code":safe_excerpt(code),"message":safe_excerpt(message),
            "detail":inner["detail"].as_str().map(safe_excerpt),
            "metadata":{"raw":inner["metadata"]["raw"].as_str().map(safe_excerpt)}}},
        "prompt_blocked":response["prompt_blocked"]==true
    });
    for field in ["retry_after", "resets_in_seconds", "reset_at", "resets_at"] {
        for obj in [inner, body] {
            if obj[field].is_number() || obj[field].as_str().is_some_and(|s| s.len() <= 64) {
                normalized["body"][field] = obj[field].clone();
                break;
            }
        }
    }
    if let Some(delay) = retry_utils::parse_retry_after_seconds(provider_headers(source), now) {
        normalized["headers"] = json!({"retry-after":delay});
    }
    super::error_classifier::classify_api_error(
        &normalized,
        options["provider"].as_str().unwrap_or_default(),
        options["model"].as_str().unwrap_or_default(),
        now,
    )
}

impl ProviderFailure {
    pub fn from_response(response: &Value, request: &Value, options: &Value) -> Option<Self> {
        let missing = !explicit_error(response);
        if missing && !super::turn_response_check::missing_reply(response) {
            return None;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let mut f = Self::classify(response, request, options, now);
        if missing {
            f.reason = FailoverReason::IncompleteResponse;
            f.repair = Default::default();
        }
        Some(f)
    }

    pub(crate) fn classify(response: &Value, request: &Value, options: &Value, now: f64) -> Self {
        let source = source_of(response);
        let body = retry_utils::reset_envelope(source, provider_body(source));
        let status = status_code(response, source, &body);
        let mut classified = classify_body(source, response, &body, status, options, now);
        // Preserve an explicit provider verdict, and never allow a partial
        // delivery to become replayable just because it mentions a disconnect.
        if request["stream"] == true
            && status.is_none()
            && !has_partial(response)
            && classified.reason == FailoverReason::Unknown
            && super::chat_completion_helpers::is_sse_connection_error(
                source["type"]
                    .as_str()
                    .or_else(|| response["error_type"].as_str())
                    .or_else(|| error_object(response)["type"].as_str())
                    .unwrap_or_default(),
                status,
                &classified.message,
            )
        {
            classified.reason = FailoverReason::Timeout;
        }
        let soft = options["api_mode"] == "codex_responses" && response["status"] == "failed";
        if soft && status.is_none() && classified.reason == FailoverReason::Unknown {
            if let Some(c) = super::turn_recovery_codex::classify_codex_soft_failure(
                "codex_responses",
                response,
                &classified.provider,
                &classified.model,
                now,
            ) {
                classified = c;
            }
        }
        let inherited = std::ptr::eq(source, response)
            || std::ptr::eq(source, error_object(response))
            || (status == Some(429)
                && [response, error_object(response)]
                    .into_iter()
                    .any(|outer| std::ptr::eq(source, retry_utils::retry_error_source(outer))));
        let headers = if std::ptr::eq(source, error_object(response))
            && source["headers"].is_null()
            && source["response"].is_null()
        {
            provider_headers(response)
        } else {
            provider_headers(source)
        };
        let retry_after = if inherited {
            retry_utils::provider_retry_after_seconds(headers, &body, now)
        } else {
            None
        };
        let reset_delay = classified.error_context["reset_at"]
            .as_f64()
            .map(|at| at - now)
            .filter(|v| v.is_finite() && *v > 0.)
            .or_else(|| retry_utils::reset_delay_from_message(&classified.message))
            .or_else(|| {
                retry_utils::reset_instant_from_message(&classified.message, now).map(|t| t - now)
            });
        let mut repair =
            super::turn_recovery::RequestEvidence::collect(&classified, request, options);
        repair.stream = super::chat_completion_helpers::stream_repair(
            status,
            &body,
            &classified.message,
            request,
            options,
        );
        let coding_overload = retry_utils::is_zai_coding_overload_error(
            options["base_url"].as_str().unwrap_or_default(),
            &classified.model,
            status,
            &body,
        );
        let cancelled = response["status"] == "cancelled"
            || response["prompt_blocked"] == true
            || response["choices"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    matches!(
                        row["finish_reason"].as_str(),
                        Some("content_filter" | "interrupted")
                    ) || matches!(
                        row["message"]["finish_reason"].as_str(),
                        Some("content_filter" | "interrupted")
                    ) || row["message"]["display_metadata"]["interrupted"] == true
                })
            })
            || response["display_metadata"]["interrupted"] == true
            || response["persistent_rejected"] == true
            || is_local_validation_error(source)
            || response["choices"][0]["finish_reason"] == "content_filter"
            || response["finish_reason"] == "content_filter"
            || nonempty(&response["refusal"])
            || nonempty(&response["choices"][0]["message"]["refusal"]);
        Self {
            reason: classified.reason,
            probe_eligible: super::chat_completion_helpers::may_probe_stream_error(
                status, request, options,
            ),
            status,
            no_fast_capacity: inherited
                && super::fast_mode::fast_mode_unprovisioned(
                    status.unwrap_or_default(),
                    headers,
                    request,
                ),
            usage: ResponseUsage::from_response(response, options),
            connect: super::turn_recovery_autorecover::is_connect_failure(source),
            partial: has_partial(response),
            retry_after,
            reset_delay,
            edge: retry_utils::edge_error_page(source, now),
            coding_overload,
            cancelled,
            repair,
        }
    }

    pub fn diagnostic(&self) -> String {
        let reason = self.reason.as_str();
        match self.status {
            Some(code) => format!("provider returned an error (HTTP {code}, {reason})"),
            None => format!("provider returned an error ({reason})"),
        }
    }
}

/// Policy is supplied by the local host, never by response fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProviderPolicy {
    pub attempts: u32,
    pub cycles: u32,
    pub attended: bool,
    pub free_tier: bool,
    pub offline_seconds: f64,
}

impl Default for ProviderPolicy {
    fn default() -> Self {
        Self {
            attempts: 3,
            cycles: 5,
            attended: false,
            free_tier: false,
            offline_seconds: 0.,
        }
    }
}

impl ProviderPolicy {
    pub fn from_options(options: &Value, config: &Value, attended: bool) -> Self {
        let setting = |key: &str| {
            options["config"]["agent"]
                .get(key)
                .unwrap_or(&config["agent"][key])
        };
        let integer = |key: &str, fallback: i64| {
            let v = setting(key);
            v.as_i64()
                .or_else(|| v.as_str()?.trim().parse().ok())
                .unwrap_or(fallback)
        };
        let offline = setting("offline_wait_minutes");
        let seconds = offline
            .as_f64()
            .or_else(|| offline.as_str()?.trim().parse().ok())
            .map(|n| n * 60.)
            .filter(|n| n.is_finite())
            .unwrap_or_default()
            .max(0.);
        Self {
            attempts: integer("api_max_retries", 3).clamp(1, u32::MAX as i64) as u32,
            cycles: super::turn_recovery_autorecover::auto_recovery_cycles(integer(
                "auto_recovery_cycles",
                i64::from(Self::default().cycles),
            )),
            attended,
            free_tier: options["provider"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("nous"))
                && (options["free_tier"] == true
                    || super::turn_failure_copy::is_free_model(
                        options["model"].as_str().unwrap_or_default(),
                    )),
            offline_seconds: seconds,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Next {
    Stop,
    Repair(&'static str),
    Compress(usize),
    Payload,
    Wait(f64),
    Cycle(f64),
    Offline,
}

#[derive(Default)]
pub(crate) struct Sequence {
    probe: Option<(
        Box<ProviderFailure>,
        Option<super::provider_outage_budget::Route>,
    )>,
    pub repairs: super::turn_recovery::Repairs,
    pub state: super::turn_recovery::RetryState,
    pub ladder: super::turn_recovery_autorecover::Recovery,
    policy: Option<ProviderPolicy>,
    pub pending: bool,
    attempt: u32,
    failures: usize,
    pub compactions: usize,
}

impl Sequence {
    pub fn probe_route_changed(&self, provider: &impl crate::Provider) -> bool {
        self.probe
            .as_ref()
            .is_some_and(|(_, route)| *route != provider.outage_route())
    }

    /// Usage for the failed attempt has already been booked. Hold only its
    /// normalized failure until the single non-streaming request completes.
    pub fn prepare_probe(
        &mut self,
        agent: &mut crate::Agent,
        provider: &impl crate::Provider,
        failure: Box<ProviderFailure>,
        remaining: usize,
    ) -> Option<Box<ProviderFailure>> {
        if let Some((original, _)) = self.probe.take() {
            self.repairs.patch.probe_nonstream = false;
            return Some(
                if failure.partial || failure.cancelled || matches!(failure.status, Some(400..=499))
                {
                    failure
                } else {
                    original
                },
            );
        }
        if !failure.probe_eligible
            || failure.partial
            || failure.cancelled
            || remaining == 0
            || failure.retry_after.is_some_and(|delay| delay > 0.)
            || agent.interrupts.is_interrupt_requested()
            || !agent.stream_probe.reserve(std::time::Instant::now())
        {
            return Some(failure);
        }
        self.pending = true;
        self.repairs.patch.probe_nonstream = true;
        self.failures = self.failures.saturating_add(1);
        agent
            .provider_failures
            .push(failure.report(self.failures, Next::Repair("stream_probe")));
        agent
            .retry_receipts
            .note_attempt("stream_probe", None, 0., str::to_owned);
        self.probe = Some((failure, provider.outage_route()));
        None
    }

    pub fn received(&mut self, agent: &mut crate::Agent) {
        self.probe = None;
        self.repairs.patch.probe_nonstream = false;
        if self.pending {
            for key in [
                "stream_probe",
                "provider_delay",
                "provider_repair",
                "provider_overflow",
                "provider_offline",
            ] {
                agent
                    .retry_receipts
                    .resolve(key, super::turn_retry_receipt::REPAIRED);
            }
        }
        self.pending = false;
        self.attempt = 0;
        self.failures = 0;
        self.compactions = 0;
        // Recovery cycles and offline time are shared across the entire turn.
        self.repairs.accepted();
    }

    fn ordinary_delay(
        &mut self,
        failure: &ProviderFailure,
        policy: ProviderPolicy,
        jitter: f64,
    ) -> f64 {
        self.state.retries = self.attempt;
        let adaptive = if failure.coding_overload {
            retry_utils::adaptive_rate_limit_backoff(self.attempt, jitter)
        } else {
            None
        };
        let fast = policy.attended
            && failure.edge
            && !matches!(
                failure.reason,
                FailoverReason::RateLimit | FailoverReason::UpstreamRateLimit
            );
        self.state
            .compute_error_backoff(failure.retry_after, adaptive, fast, jitter)
    }

    fn decide(
        &mut self,
        f: &ProviderFailure,
        policy: ProviderPolicy,
        remaining: usize,
        jitter: f64,
    ) -> Next {
        use FailoverReason::*;
        self.failures = self.failures.saturating_add(1);
        if f.partial || f.cancelled || remaining == 0 {
            return Next::Stop;
        }
        if f.reason == IncompleteResponse {
            self.attempt = self.attempt.saturating_add(1);
            return if self.attempt < policy.attempts {
                Next::Wait(retry_utils::jittered_backoff(
                    self.attempt,
                    5.,
                    120.,
                    0.5,
                    jitter,
                ))
            } else {
                Next::Stop
            };
        }
        if matches!(f.status, Some(401 | 403 | 404)) {
            return Next::Stop;
        }
        if let Some(repair) = self.repairs.correct(&f.repair, &mut self.state) {
            return Next::Repair(repair);
        }
        if f.repair.payload.is_some() {
            return Next::Payload;
        }
        if f.repair.output_error {
            return Next::Stop;
        }
        if let Some(n) = f
            .repair
            .window
            .filter(|_| matches!(f.reason, ContextOverflow | FormatError | Unknown))
        {
            return Next::Compress(n);
        }
        if !matches!(
            f.reason,
            Timeout | Overloaded | ServerError | RateLimit | UpstreamRateLimit
        ) {
            return Next::Stop;
        }
        if matches!(f.status, Some(400..=499)) && !matches!(f.status, Some(408 | 429)) {
            return Next::Stop;
        }
        if policy.attended
            && policy.free_tier
            && matches!(f.reason, RateLimit | UpstreamRateLimit)
            && f.retry_after
                .is_some_and(|v| v > retry_utils::LIVE_RETRY_WAIT_CAP_S)
        {
            return Next::Stop;
        }
        self.attempt = self.attempt.saturating_add(1);
        if f.connect && f.status.is_none() && policy.offline_seconds > self.ladder.offline_waited_s
        {
            return Next::Offline;
        }
        self.after_network(f, policy, jitter)
    }

    fn after_network(&mut self, f: &ProviderFailure, policy: ProviderPolicy, jitter: f64) -> Next {
        use super::turn_recovery_autorecover::{Charge, Decision};
        let max = if f.coding_overload && policy.attempts > 1 {
            policy
                .attempts
                .max(4 + retry_utils::ZAI_LONG_BACKOFF.len() as u32)
        } else {
            policy.attempts.max(1)
        };
        if self.attempt < max {
            return Next::Wait(self.ordinary_delay(f, policy, jitter));
        }
        let grant = Charge {
            attempt: self.ladder.cycles_used.saturating_add(1),
            remaining_s: retry_utils::RETRY_AFTER_CAP_S,
        };
        if let Decision::Wait(delay) = self.ladder.auto_recover_after_exhaustion(
            policy.cycles,
            f.reason,
            f.partial,
            Some(grant),
            f.retry_after,
            jitter,
        ) {
            self.attempt = 0;
            Next::Cycle(delay)
        } else {
            Next::Stop
        }
    }

    fn pause(
        agent: &mut crate::Agent,
        provider: &mut impl crate::Provider,
        delay: f64,
        cause: &str,
    ) -> Result<(), String> {
        if agent.interrupts.is_interrupt_requested() {
            return Err("turn interrupted".into());
        }
        provider
            .wait_for_provider_retry(std::time::Duration::from_secs_f64(delay), &agent.interrupts);
        agent
            .retry_receipts
            .note_attempt(cause, None, delay, str::to_owned);
        if agent.interrupts.is_interrupt_requested() {
            return Err("turn interrupted".into());
        }
        Ok(())
    }

    // Only a host that already owns the transport can report connectivity.
    // A JSON response cannot select a network destination or initiate probes.
    fn offline(
        &mut self,
        agent: &mut crate::Agent,
        provider: &mut impl crate::Provider,
        policy: ProviderPolicy,
    ) -> Result<bool, String> {
        use super::turn_recovery_autorecover::Decision;
        let start = std::time::Instant::now();
        let mut elapsed: f64 = 0.;
        let limit = policy.offline_seconds;
        if !limit.is_finite() {
            return Ok(false);
        }
        loop {
            if agent.interrupts.is_interrupt_requested() {
                return Err("turn interrupted".into());
            }
            let Some(connected) = provider.connection_reachable() else {
                self.ladder.wait_for_network(elapsed, limit, true, 0.);
                return Ok(false);
            };
            match self.ladder.wait_for_network(
                elapsed,
                limit,
                connected,
                super::turn_empty_response::jitter_sample(),
            ) {
                Decision::Wait(delay) if delay > 0. => {
                    if elapsed == 0. {
                        provider.session_warning("接続が復旧するまで待機します。".into());
                    }
                    Self::pause(agent, provider, delay, "provider_offline")?;
                    elapsed = (elapsed + delay).max(start.elapsed().as_secs_f64());
                }
                Decision::Resume => {
                    self.attempt = 0;
                    return Ok(true);
                }
                _ => return Ok(false),
            }
        }
    }

    pub fn handle(
        &mut self,
        agent: &mut crate::Agent,
        provider: &mut impl crate::Provider,
        f: &ProviderFailure,
        remaining: usize,
        mut outage: Option<&mut super::provider_outage_budget::Budget<'_>>,
    ) -> Result<Next, String> {
        let policy = *self
            .policy
            .get_or_insert_with(|| provider.provider_policy());
        let jitter = super::turn_empty_response::jitter_sample();
        let mut action = self.decide(f, policy, remaining, jitter);
        self.pending = true;
        if let (Next::Payload, Some(limit)) = (action, f.repair.payload) {
            if self.repairs.patch.payload.shrink(agent, provider, limit) {
                action = Next::Repair("payload_images");
            } else if limit.user_too_large || agent.history().len() <= 1 {
                action = Next::Stop;
            }
        }
        if action == Next::Offline {
            let resumed = self.offline(agent, provider, policy);
            if resumed.is_err() || resumed == Ok(true) {
                agent
                    .provider_failures
                    .push(f.report(self.failures, action));
                return resumed.map(|_| action);
            }
            action = self.after_network(f, policy, jitter);
        }
        let mut charged = None;
        if let Some(budget) = outage
            .as_deref_mut()
            .filter(|_| !f.connect || f.status.is_some())
        {
            if matches!(action, Next::Cycle(_)) {
                if let Some(grant) = budget.charge(policy.cycles)? {
                    let delay = super::turn_recovery_autorecover::ladder_wait_seconds(
                        grant.attempt,
                        f.retry_after,
                        jitter,
                    );
                    action = Next::Cycle(budget.wait(grant, delay)?);
                    charged = Some(grant);
                } else {
                    provider.session_warning(
                        "このセッションの自動復旧が上限または期限に達しました。".into(),
                    );
                    action = Next::Stop;
                }
            } else if action == Next::Stop
                && policy.cycles > 0
                && self.ladder.cycles_used >= policy.cycles
            {
                budget.close_spent()?;
            }
        }
        agent
            .provider_failures
            .push(f.report(self.failures, action));
        match action {
            Next::Wait(delay) | Next::Cycle(delay) => {
                let reason = match action {
                    Next::Cycle(_) => {
                        let (number, total) = charged
                            .map(|g| (g.attempt, g.total))
                            .unwrap_or((self.ladder.cycles_used, policy.cycles));
                        format!("自動復旧 {number}/{total}")
                    }
                    _ => format!("再要求 {} 回目", self.attempt),
                };
                let mut warning =
                    format!("{}。{delay:.1}秒後に再要求します（{reason}）。", f.label());
                if matches!(
                    f.reason,
                    FailoverReason::RateLimit | FailoverReason::UpstreamRateLimit
                ) {
                    if let Some(n) = f.reset_delay.filter(|v| *v >= 60.) {
                        warning.push_str(&format!(
                            " 利用枠の回復目安は{}分後です。",
                            (n / 60.).ceil() as u64
                        ));
                    }
                }
                provider.session_warning(warning);
                let waited = Self::pause(agent, provider, delay, "provider_delay");
                if let (Some(budget), Some(grant)) = (outage, charged) {
                    if waited.is_err() {
                        let _ = budget.finish(true);
                    } else if !budget.recheck(grant)? {
                        if let Some(last) = agent.provider_failures.last_mut() {
                            last["action"] = json!("stop")
                        }
                        return Ok(Next::Stop);
                    }
                }
                waited?;
            }
            Next::Repair(key) => {
                let field = match key {
                    "stream_options" => "利用量通知",
                    "stream_unavailable" => "ストリーミング",
                    "audio_budget" => "音声の長さ（以前のクリップを省略）",
                    "schema_grammar" => "ツール定義の書式",
                    "context_management" => "サーバー側の圧縮設定",
                    "text_only" => "画像付きの入力（テキストのみ送信）",
                    "reasoning_fields" => "過去の推論欄",
                    "payload_images" => "画像サイズ",
                    "credit_limit" | "output_limit" => "出力上限",
                    "codex_replay" | "thinking_signature" => "過去の推論情報",
                    _ => "推論設定",
                };
                provider.session_warning(format!(
                    "プロバイダーの拒否に応じて{field}を調整し、再要求します。"
                ));
                agent
                    .retry_receipts
                    .note_attempt("provider_repair", None, 0., str::to_owned);
            }
            Next::Stop | Next::Compress(_) | Next::Payload | Next::Offline => {}
        }
        Ok(action)
    }
}

impl ProviderFailure {
    fn label(&self) -> &'static str {
        match self.reason {
            FailoverReason::RateLimit | FailoverReason::UpstreamRateLimit => {
                "プロバイダーの利用制限に達しました"
            }
            FailoverReason::IncompleteResponse => "応答にメッセージがありません",
            FailoverReason::Timeout => "プロバイダーの応答がタイムアウトしました",
            FailoverReason::Overloaded => "プロバイダーが混雑しています",
            _ => "プロバイダーで一時的な障害が発生しました",
        }
    }
    fn report(&self, number: usize, next: Next) -> Value {
        let (action, delay) = match next {
            Next::Stop => ("stop", None),
            Next::Repair(k) => (k, None),
            Next::Compress(_) => ("compress", None),
            Next::Payload => ("compress_payload", None),
            Next::Offline => ("offline", None),
            Next::Wait(s) => ("retry", Some(s)),
            Next::Cycle(s) => ("auto_recovery", Some(s)),
        };
        json!({"attempt":number,"reason":self.reason.as_str(),"status":self.status,
               "action":action,"wait_seconds":delay,"partial":self.partial})
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct UnrecoveredErrorVerdict {
        action: String,
        active_system_prompt: serde_json::Value,
        retry_count: serde_json::Value,
        compression_attempts: serde_json::Value,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        failed,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ErrorContext {
        reset_at,
    }
}

#[cfg(test)]
mod provider_plan_tests {
    use super::*;
    use Next::*;
    fn failure(v: Value) -> ProviderFailure {
        ProviderFailure::from_response(&v, &Value::Null, &Value::Null).unwrap()
    }
    fn decide(f: &ProviderFailure) -> Next {
        Sequence::default().decide(f, ProviderPolicy::default(), 1, 0.)
    }
    fn http(status: u16) -> ProviderFailure {
        failure(json!({"error":{"status_code":status,"message":"problem"}}))
    }
    fn steps(f: &ProviderFailure, policy: ProviderPolicy, count: usize) -> Vec<Next> {
        let mut seq = Sequence::default();
        (0..count).map(|_| seq.decide(f, policy, 1, 0.)).collect()
    }
    #[test]
    fn stream_boundary_error_route_selection() {
        let request = json!({"stream":true,"stream_options":{"include_usage":true}});
        for (options, msg, expected) in [
            (
                json!({}),
                "Streaming not supported",
                Repair("stream_unavailable"),
            ),
            (
                json!({"provider":"llama.cpp"}),
                "Streaming not supported",
                Stop,
            ),
            (
                json!({"api_mode":"anthropic_messages"}),
                "Unexpected event order",
                Repair("stream_unavailable"),
            ),
            (
                json!({"api_mode":"anthropic_messages","provider":"bedrock"}),
                "Unexpected event order",
                Stop,
            ),
            (json!({}), "Unexpected event order", Stop),
        ] {
            let error = json!({"status_code":400,"error":{"message":msg}});
            assert_eq!(
                decide(&ProviderFailure::from_response(&error, &request, &options).unwrap()),
                expected
            );
        }
        let error = json!({"error":{"code":"provider_stream_empty_frame"}});
        assert_eq!(
            decide(&ProviderFailure::from_response(&error, &request, &Value::Null).unwrap()),
            Repair("stream_unavailable")
        );
    }
    #[test]
    fn stream_boundary_never_use_echoed_inputs() {
        use crate::agent::chat_completion_helpers::rejects_stream_options;
        let body = json!({"detail":[{"loc":["other"],"type":"extra_forbidden","input":"stream_options"},{"loc":["stream_options"],"type":"invalid"}]});
        assert!(!rejects_stream_options(Some(422), &body, ""));
        let body = json!({"error":{"param":"stream_options","message":"Unrecognized argument"}});
        assert!(rejects_stream_options(Some(400), &body, ""));
        for status in [None, Some(403), Some(429), Some(500)] {
            assert!(!rejects_stream_options(status, &body, ""));
        }
    }
    #[test]
    fn defaults_and_local_settings() {
        assert_eq!(
            ProviderPolicy::from_options(&Value::Null, &Value::Null, false),
            ProviderPolicy::default()
        );
        let cfg = json!({"agent":{"api_max_retries":" 7 ","auto_recovery_cycles":2,"offline_wait_minutes":"0.5"}});
        assert_eq!(
            ProviderPolicy::from_options(
                &json!({"config":{"agent":{"api_max_retries":1}}}),
                &cfg,
                true
            ),
            ProviderPolicy {
                attempts: 1,
                cycles: 2,
                attended: true,
                free_tier: false,
                offline_seconds: 30.
            }
        );
        let p =
            ProviderPolicy::from_options(&json!({"provider":"Nous","free_tier":true}), &cfg, false);
        assert!(p.free_tier);
        assert_eq!(p.attempts, 7);
        assert!(
            !ProviderPolicy::from_options(
                &json!({"provider":"other","free_tier":true}),
                &cfg,
                false
            )
            .free_tier
        );
    }
    #[test]
    fn default_recovery_budget() {
        let config = crate::hermes_cli::config_defaults::default_config();
        let policy = ProviderPolicy::from_options(&Value::Null, &config, false);
        assert_eq!(policy.cycles, 5);
        assert_eq!(policy.cycles, ProviderPolicy::default().cycles);
        assert_eq!(config["agent"]["auto_recovery_cycles"], 5);
        let once = ProviderPolicy {
            attempts: 1,
            ..policy
        };
        assert_eq!(
            steps(&http(503), once, 6),
            [
                Cycle(15.),
                Cycle(30.),
                Cycle(60.),
                Cycle(60.),
                Cycle(60.),
                Stop
            ]
        );
        for code in [401, 402, 403, 422, 429] {
            assert_eq!(steps(&http(code), once, 1), [Stop]);
        }
        let off = ProviderPolicy::from_options(
            &json!({"config":{"agent":{"auto_recovery_cycles":0}}}),
            &config,
            false,
        );
        assert_eq!(steps(&http(503), off, 3), [Wait(2.), Wait(4.), Stop]);
    }
    #[test]
    fn configuration_boundaries() {
        for (v, a, c, s) in [
            (json!(-1), 1, 0, 0.),
            (json!(0), 1, 0, 0.),
            (json!("NaN"), 3, 5, 0.),
            (json!("inf"), 3, 5, 0.),
            (json!(true), 3, 5, 0.),
            (json!(1.5), 3, 5, 90.),
            (json!(4294967296u64), u32::MAX, u32::MAX, 257698037760.),
        ] {
            let p = ProviderPolicy::from_options(
                &Value::Null,
                &json!({"agent":{"api_max_retries":v,"auto_recovery_cycles":v,"offline_wait_minutes":v}}),
                false,
            );
            assert_eq!((p.attempts, p.cycles, p.offline_seconds), (a, c, s), "{v}");
        }
    }
    #[test]
    fn temporary_http_failures() {
        for code in [408, 429, 500, 502, 503, 504, 520, 522, 524, 529, 599] {
            let f = http(code);
            assert_eq!(f.status, Some(code));
            assert_eq!(
                steps(
                    &f,
                    ProviderPolicy {
                        cycles: 0,
                        ..Default::default()
                    },
                    3
                ),
                [Wait(2.), Wait(4.), Stop],
                "{code}"
            );
        }
    }
    #[test]
    fn permanent_status_cannot_be_overridden_by_nested_hint() {
        for code in [400, 401, 402, 403, 404, 405, 409, 410, 413, 415, 422, 451] {
            for msg in [
                "connection refused",
                "retry after 2s",
                "server error",
                "unknown",
            ] {
                let f = failure(
                    json!({"status_code":code,"error":{"status_code":429,"message":msg,"retry_after":1}}),
                );
                assert_eq!(f.status, Some(code));
                assert_eq!(decide(&f), Stop, "{code} {msg}");
            }
        }
    }
    #[test]
    fn transport_encodings() {
        for v in [
            json!({"status_code":"429"}),
            json!({"error":{"code":"429"}}),
            json!({"error_type":429}),
            json!({"error":true,"body":{"status":429}}),
            json!({"status":"failed","response":{"status_code":429}}),
            json!({"error":"wrapped","cause":{"status_code":429}}),
            json!({"choices":[{"message":{"error":{"status_code":429}}}]}),
        ] {
            let f = failure(v.clone());
            assert_eq!(f.status, Some(429), "{v}");
            assert_eq!(decide(&f), Wait(2.), "{v}");
        }
    }
    #[test]
    fn provider_codes_without_http() {
        for code in [
            "server_error",
            "internal",
            "api_error",
            "unavailable",
            "rate_limit_error",
            "throttled",
            "rate_limit_exceeded",
            "resource_exhausted",
            "deadline_exceeded",
        ] {
            let f = failure(json!({"error":{"code":code}}));
            assert_eq!(decide(&f), Wait(2.), "{code}");
        }
    }
    #[test]
    fn pure_error_strings_are_not_statuses() {
        for v in [
            json!({"error":"429"}),
            json!({"error":true}),
            json!({"status":"failed"}),
            json!({"finish_reason":"error"}),
            json!({"error_type":"made_up"}),
        ] {
            let f = failure(v.clone());
            assert_eq!(f.status, None);
            assert_eq!(decide(&f), Stop, "{v}");
        }
    }
    #[test]
    fn error_headers_and_bodies() {
        for (v, seconds) in [
            (
                json!({"error":{"status_code":429,"retry_after":5},"headers":{"Retry-After":"7"}}),
                7.,
            ),
            (
                json!({"error":{"status_code":429,"headers":{"Retry-After":9}},"headers":{"Retry-After":7}}),
                9.,
            ),
            (json!({"status_code":429,"error":{"retry_after":13}}), 13.),
            (
                json!({"error":true,"cause":{"status_code":429,"retry_after":18}}),
                18.,
            ),
            (
                json!({"error":true,"cause":{"status_code":503,"retry_after":18}}),
                2.,
            ),
            (
                json!({"error":true,"context":{"status_code":429,"retry_after":18}}),
                2.,
            ),
            (
                json!({"status_code":503,"response":{"headers":{"Retry-After":1000}}}),
                600.,
            ),
            (json!({"status_code":503,"headers":{"Retry-After":0}}), 2.),
            (
                json!({"status_code":503,"error":{"message":"retry after 200 seconds"}}),
                2.,
            ),
        ] {
            assert_eq!(decide(&failure(v.clone())), Wait(seconds), "{v}")
        }
    }
    #[test]
    fn explicit_reset_does_not_set_sleep() {
        for v in [
            json!({"resets_in_seconds":3600}),
            json!({"reset_at":3700}),
            json!({"resets_at":3700}),
            json!({"message":"quota resets in 1 hour"}),
        ] {
            let f = ProviderFailure::classify(
                &json!({"status_code":429,"error":v}),
                &Value::Null,
                &Value::Null,
                100.,
            );
            assert_eq!(f.reset_delay, Some(3600.), "{v}");
            assert_eq!(decide(&f), Wait(2.));
        }
    }
    #[test]
    fn cancellation_and_local_errors_terminate() {
        for mut body in [
            json!({"status":"cancelled"}),
            json!({"persistent_rejected":true}),
            json!({"type":"ValueError"}),
            json!({"type":"TypeError"}),
            json!({"finish_reason":"content_filter"}),
            json!({"refusal":"no"}),
            json!({"choices":[{"finish_reason":"content_filter"}]}),
        ] {
            body["status_code"] = json!(503);
            assert_eq!(decide(&failure(body.clone())), Stop, "{body}");
        }
    }
    #[test]
    fn no_retry_after_output() {
        for row in [
            json!({"content":"x"}),
            json!({"content":[{}]}),
            json!({"tool_calls":[{}]}),
            json!({"function_call":{"name":"todo"}}),
            json!({"refusal":"x"}),
            json!({"reasoning":"x"}),
            json!({"reasoning_content":"x"}),
            json!({"text":"x"}),
        ] {
            for mut body in [
                row.clone(),
                json!({"choices":[{"delta":row}]}),
                json!({"choices":[{"message":row}]}),
                json!({"choices":[{},{"delta":row}]}),
            ] {
                body["status_code"] = json!(503);
                let f = failure(body.clone());
                assert!(f.partial, "{body}");
                assert_eq!(decide(&f), Stop);
            }
        }
        for mut body in [
            json!({"output":[{}]}),
            json!({"output_text":"x"}),
            json!({"_partial_stream":true}),
            json!({"_clean_eof":true}),
            json!({"_dropped_tool_names":["todo"]}),
        ] {
            body["status_code"] = json!(429);
            assert_eq!(decide(&failure(body)), Stop);
        }
    }
    #[test]
    fn missing_choice_has_its_own_schedule() {
        for body in [
            Value::Null,
            json!({}),
            json!({"choices":null}),
            json!({"choices":[]}),
            json!({"choices":[{}]}),
            json!({"choices":[null]}),
            json!({"choices":[{"message":null}]}),
        ] {
            let f = failure(body);
            assert_eq!(f.reason, FailoverReason::IncompleteResponse);
            assert_eq!(
                steps(
                    &f,
                    ProviderPolicy {
                        cycles: 1,
                        ..Default::default()
                    },
                    3
                ),
                [Wait(5.), Wait(10.), Stop]
            );
        }
    }
    #[test]
    fn incomplete_is_distinct_from_interruption_and_valid_empty() {
        for v in [
            json!({"role":"assistant","content":""}),
            json!({"role":"user"}),
            json!({"choices":[{"message":{"role":"assistant","content":""}}]}),
            json!({"choices":[{"finish_reason":"interrupted"}]}),
            json!({"choices":[],"_overflow_terminal":true}),
            json!({"choices":[{"delta":{"content":"x"}}]}),
            json!({"choices":"bad"}),
            json!({"choices":[{"finish_reason":"content_filter"}]}),
            json!({"error":true,"finish_reason":"interrupted"}),
        ] {
            assert!(
                ProviderFailure::from_response(&v, &Value::Null, &Value::Null).is_none(),
                "{v}"
            );
        }
    }
    #[test]
    fn bounded_delays() {
        let mut seq = Sequence::default();
        let p = ProviderPolicy {
            attempts: 15,
            ..Default::default()
        };
        for expected in [3., 6., 12., 24., 48., 90., 90., 90.] {
            assert_eq!(seq.decide(&http(500), p, 1, 1.), Wait(expected));
        }
        assert_eq!(seq.decide(&http(500), p, 0, 0.), Stop);
    }
    #[test]
    fn unattended_and_attended_edge_pages() {
        let f =
            failure(json!({"status_code":502,"body":{"cloudflare_error":true,"retry_after":30}}));
        assert_eq!(decide(&f), Wait(30.));
        let p = ProviderPolicy {
            attended: true,
            ..Default::default()
        };
        let mut seq = Sequence::default();
        assert_eq!(seq.decide(&f, p, 1, 1.), Wait(0.75));
        assert_eq!(seq.decide(&f, p, 1, 0.), Wait(30.));
        seq.received(&mut crate::Agent::default());
        assert_eq!(seq.decide(&f, p, 1, 0.), Wait(30.));
    }
    #[test]
    fn attended_long_wait_only_for_paid_routes() {
        for attended in [false, true] {
            for free_tier in [false, true] {
                let p = ProviderPolicy {
                    attended,
                    free_tier,
                    ..Default::default()
                };
                for n in [30, 60, 61, 900] {
                    let f = failure(json!({"status_code":429,"retry_after":n}));
                    let expected = if attended && free_tier && n > 60 {
                        Stop
                    } else {
                        Wait(n.min(600) as f64)
                    };
                    assert_eq!(steps(&f, p, 1), [expected]);
                }
            }
        }
    }
    #[test]
    fn recovery_cycles_require_transient_evidence() {
        let p = ProviderPolicy {
            attempts: 2,
            cycles: 2,
            ..Default::default()
        };
        assert_eq!(
            steps(&http(503), p, 6),
            [Wait(2.), Cycle(15.), Wait(2.), Cycle(30.), Wait(2.), Stop]
        );
        assert_eq!(steps(&http(429), p, 2), [Wait(2.), Stop]);
        let p = ProviderPolicy {
            attempts: 1,
            cycles: 4,
            ..Default::default()
        };
        assert_eq!(
            steps(&http(408), p, 5),
            [Cycle(15.), Cycle(30.), Cycle(60.), Cycle(60.), Stop]
        );
        assert_eq!(
            steps(&failure(json!({"status_code":502,"retry_after":900})), p, 1),
            [Cycle(120.)]
        );
    }
    #[test]
    fn coding_route_long_backoff_is_bounded() {
        let f = ProviderFailure::classify(
            &json!({"status_code":429,"error":{"code":1305}}),
            &Value::Null,
            &json!({"base_url":"https://api.z.ai/api/coding/paas/v4","model":"glm-5.2"}),
            0.,
        );
        assert_eq!(
            steps(&f, ProviderPolicy::default(), 8),
            [
                Wait(2.),
                Wait(4.),
                Wait(8.),
                Wait(30.),
                Wait(60.),
                Wait(90.),
                Wait(120.),
                Stop
            ]
        );
        assert_eq!(
            steps(
                &f,
                ProviderPolicy {
                    attempts: 1,
                    ..Default::default()
                },
                1
            ),
            [Stop]
        );
    }
    #[test]
    fn diagnostic_is_redacted_and_utf8_safe() {
        let raw = format!("private {}🦀", "日".repeat(3000));
        assert!(safe_excerpt(&raw).len() <= 8192);
        let f = failure(
            json!({"status_code":503,"error":{"message":raw,"metadata":{"raw":"private"}},"headers":{"Authorization":"private"}}),
        );
        for text in [
            f.diagnostic(),
            f.report(1, Wait(2.)).to_string(),
            format!("{f:?}"),
        ] {
            assert!(!text.contains("private"));
        }
    }
}
