use crate::agent::agent_runtime_helpers::{ContinuationPolicy, HealMonitor, RepairScope};
pub use crate::agent::chat_completion_helpers::StreamEvent;
use crate::agent::chat_completion_helpers::{ReaderUpdate, REPETITION_ERROR};
use crate::agent::empty_response_guard::EmptyResponseGuard;
use crate::agent::interrupt_control::InterruptControl;
use crate::agent::reasoning_carriers::{
    active_keys, remember_carriers, CarrierKeys, StreamCarriers,
};
use crate::agent::{
    turn_api_error::{Attempt, ProviderPolicy},
    turn_recovery::RetryPatch,
};
use crate::agent::{turn_response_check::TurnReply, turn_truncation::RetryOptions};
use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
pub trait Provider {
    fn begin_user_turn(&mut self, _history: &[Value]) {}
    /// Implementations with structured failures can opt into recovery.
    /// A plain transport Err is never parsed as an HTTP response.
    fn attempt_for_turn(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
        retry: RetryOptions,
        _patch: &RetryPatch,
    ) -> Result<Attempt, String> {
        self.complete_for_turn(history, control, retry)
            .map(Box::new)
            .map(Attempt::Reply)
    }
    /// An unbound transport uses the current turn's allowance only.
    fn outage_route(&self) -> Option<crate::agent::provider_outage_budget::Route> {
        None
    }
    fn provider_policy(&self) -> ProviderPolicy {
        ProviderPolicy::default()
    }
    fn wait_for_provider_retry(&mut self, delay: std::time::Duration, control: &InterruptControl) {
        crate::agent::turn_empty_response::wait_for_retry(delay, control);
    }
    /// Return a smaller inline data URL using the host's local codec.
    /// This callback is never given a remote URL.
    fn shrink_inline_image(&mut self, _source: &str, _target_bytes: usize) -> Option<String> {
        None
    }
    /// Only the host can attest that its connection is unavailable.
    fn connection_reachable(&mut self) -> Option<bool> {
        None
    }

    /// Consulted once at the first empty multi-step completion.
    fn empty_response_guard(&self) -> EmptyResponseGuard {
        EmptyResponseGuard::default()
    }

    /// Hosts with a scheduler can supply their own interruptible wait.
    fn wait_for_empty_retry(&mut self, delay: std::time::Duration, control: &InterruptControl) {
        crate::agent::turn_empty_response::wait_for_retry(delay, control);
    }
    /// Multi-step providers may return truncation metadata to request
    /// recovery. Single-shot implementations keep their existing behavior.
    fn complete_for_turn(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
        _retry: RetryOptions,
    ) -> Result<TurnReply, String> {
        self.complete_interruptible(history, control)
            .map(TurnReply::single)
    }
    /// Used only by the tool-capable turn loop, never by answer-only recovery.
    fn continuation_policy(&self) -> ContinuationPolicy {
        // A custom backend may only offer a single, tool-free response.
        ContinuationPolicy {
            has_tools: false,
            ..Default::default()
        }
    }
    /// Optional, out-of-band session diagnostics. No model input is changed.
    fn session_warning(&mut self, _message: String) {}
    fn repair_scope_mut(&mut self) -> Option<&mut RepairScope> {
        None
    }
    /// Answer-only resume retains usage without opting into tool or length recovery.
    fn answer_only_reply(&mut self, history: &[Value]) -> Result<TurnReply, String> {
        self.answer_only(history).map(TurnReply::single)
    }
    fn answer_only(&mut self, history: &[Value]) -> Result<Value, String> {
        self.complete(history)
    }
    fn complete_interruptible(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
    ) -> Result<Value, String> {
        if control.is_interrupt_requested() {
            return Err("turn interrupted".into());
        }
        self.complete(history)
    }
    fn answer_only_interruptible(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
    ) -> Result<Value, String> {
        if control.is_interrupt_requested() {
            return Err("turn interrupted".into());
        }
        self.answer_only(history)
    }
    /// Return an assistant message (not a full completion envelope).
    fn complete(&mut self, history: &[Value]) -> Result<Value, String>;
}

pub struct Stdio;
impl Stdio {
    /// Receives status on the calling thread. An empty line clears the status.
    pub fn with_wait_notices(mut notify: impl FnMut(&str)) -> impl Provider {
        ObservedStdio {
            speed: Default::default(),
            attended: true,
            notify: move |event| {
                if let StreamEvent::Wait(line) = event {
                    notify(&line)
                }
            },
            scope: RepairScope::default(),
            preview: false,
            options: Value::Null,
        }
    }
    /// Receives provisional SSE events and wait notices on the calling thread.
    pub fn with_stream_events(notify: impl FnMut(StreamEvent)) -> impl Provider {
        Self::with_request_options(Value::Null, notify)
    }
    /// Local request options never select or contact a remote service.
    pub fn with_request_options(options: Value, notify: impl FnMut(StreamEvent)) -> impl Provider {
        Self::with_heal_monitor(options, HealMonitor::default(), notify)
    }
    pub fn with_heal_monitor(
        options: Value,
        monitor: HealMonitor,
        notify: impl FnMut(StreamEvent),
    ) -> impl Provider {
        let scope = RepairScope::new(monitor, options["session_id"].as_str().unwrap_or_default());
        ObservedStdio {
            speed: Default::default(),
            attended: options["attended"] == true,
            notify,
            preview: true,
            options,
            scope,
        }
    }
    pub fn terminal(quiet: bool) -> impl Provider {
        use std::io::IsTerminal;
        let enabled =
            !quiet && io::stderr().is_terminal() && std::env::var("TERM").as_deref() != Ok("dumb");
        ObservedStdio {
            speed: Default::default(),
            attended: enabled,
            notify: move |event| {
                if enabled {
                    match event {
                        StreamEvent::Wait(line) => {
                            let _ = write!(io::stderr(), "\r\x1b[2K{line}");
                        }
                        StreamEvent::Warning(line) => {
                            let _ = writeln!(io::stderr(), "\r\x1b[2K{line}");
                        }
                        _ => {}
                    }
                }
            },
            preview: false,
            options: Value::Null,
            scope: RepairScope::default(),
        }
    }
}
struct ObservedStdio<F> {
    speed: crate::agent::fast_mode::Window,
    attended: bool,
    scope: RepairScope,
    notify: F,
    preview: bool,
    options: Value,
}
impl<F: FnMut(StreamEvent)> Provider for ObservedStdio<F> {
    fn begin_user_turn(&mut self, history: &[Value]) {
        self.speed
            .begin_turn(&self.options, history, std::time::Instant::now())
    }
    fn outage_route(&self) -> Option<crate::agent::provider_outage_budget::Route> {
        let part = |k: &str| self.options[k].as_str().unwrap_or_default();
        Some(crate::agent::provider_outage_budget::Route::new(
            part("provider"),
            part("base_url"),
            part("model"),
        ))
    }
    fn provider_policy(&self) -> ProviderPolicy {
        ProviderPolicy::from_options(&self.options, &local_config(), self.attended)
    }
    fn attempt_for_turn(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
        retry: RetryOptions,
        patch: &RetryPatch,
    ) -> Result<Attempt, String> {
        let active = self.speed.apply(&self.options, std::time::Instant::now());
        let result = invoke(
            history,
            RequestKind::Turn(retry, Some(patch)),
            control,
            &mut self.notify,
            self.preview,
            &active,
            Some(&self.scope),
        );
        if matches!(&result,Ok(Attempt::Failed(f)) if f.no_fast_capacity) {
            if let Some(model) = self.options["model"].as_str() {
                self.speed.mark_unavailable(model);
            }
        }
        result
    }
    fn empty_response_guard(&self) -> EmptyResponseGuard {
        local_empty_guard(&self.options)
    }
    fn complete_for_turn(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
        retry: RetryOptions,
    ) -> Result<TurnReply, String> {
        exchange(
            history,
            RequestKind::Turn(retry, None),
            control,
            &mut self.notify,
            self.preview,
            &self.options,
            Some(&self.scope),
        )
    }
    fn answer_only_reply(&mut self, history: &[Value]) -> Result<TurnReply, String> {
        exchange(
            history,
            RequestKind::Resume,
            &InterruptControl::default(),
            &mut self.notify,
            self.preview,
            &self.options,
            Some(&self.scope),
        )
    }
    fn continuation_policy(&self) -> ContinuationPolicy {
        local_policy(&self.options)
    }
    fn session_warning(&mut self, message: String) {
        (self.notify)(StreamEvent::Warning(message));
    }
    fn repair_scope_mut(&mut self) -> Option<&mut RepairScope> {
        Some(&mut self.scope)
    }
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        self.complete_interruptible(history, &InterruptControl::default())
    }
    fn answer_only(&mut self, history: &[Value]) -> Result<Value, String> {
        self.answer_only_interruptible(history, &InterruptControl::default())
    }
    fn complete_interruptible(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
    ) -> Result<Value, String> {
        exchange(
            history,
            RequestKind::Single,
            control,
            &mut self.notify,
            self.preview,
            &self.options,
            Some(&self.scope),
        )
        .map(|r| r.message)
    }
    fn answer_only_interruptible(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
    ) -> Result<Value, String> {
        exchange(
            history,
            RequestKind::Answer,
            control,
            &mut self.notify,
            self.preview,
            &self.options,
            Some(&self.scope),
        )
        .map(|r| r.message)
    }
}
fn local_empty_guard(options: &Value) -> EmptyResponseGuard {
    let config = local_config();
    EmptyResponseGuard::new(
        options["config"]["agent"]
            .get("empty_response_guard")
            .unwrap_or(&config["agent"]["empty_response_guard"]),
    )
}
fn local_config() -> Value {
    crate::amateras_constants::get_amateras_home()
        .and_then(|home| crate::hermes_cli::config_backend::read_config_doc(&home))
        .unwrap_or_default()
}
fn local_policy(options: &Value) -> ContinuationPolicy {
    ContinuationPolicy::from_options(options, &local_config())
}
impl Provider for Stdio {
    fn outage_route(&self) -> Option<crate::agent::provider_outage_budget::Route> {
        Some(Default::default())
    }
    fn provider_policy(&self) -> ProviderPolicy {
        ProviderPolicy::from_options(&Value::Null, &local_config(), false)
    }
    fn attempt_for_turn(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
        retry: RetryOptions,
        patch: &RetryPatch,
    ) -> Result<Attempt, String> {
        invoke(
            history,
            RequestKind::Turn(retry, Some(patch)),
            control,
            &mut |_| {},
            false,
            &Value::Null,
            None,
        )
    }
    fn empty_response_guard(&self) -> EmptyResponseGuard {
        local_empty_guard(&Value::Null)
    }
    fn complete_for_turn(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
        retry: RetryOptions,
    ) -> Result<TurnReply, String> {
        exchange(
            history,
            RequestKind::Turn(retry, None),
            control,
            &mut |_| {},
            false,
            &Value::Null,
            None,
        )
    }
    fn answer_only_reply(&mut self, history: &[Value]) -> Result<TurnReply, String> {
        exchange(
            history,
            RequestKind::Resume,
            &InterruptControl::default(),
            &mut |_| {},
            false,
            &Value::Null,
            None,
        )
    }
    fn continuation_policy(&self) -> ContinuationPolicy {
        local_policy(&Value::Null)
    }
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        self.complete_interruptible(history, &InterruptControl::default())
    }
    fn answer_only(&mut self, history: &[Value]) -> Result<Value, String> {
        self.answer_only_interruptible(history, &InterruptControl::default())
    }
    fn complete_interruptible(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
    ) -> Result<Value, String> {
        exchange(
            history,
            RequestKind::Single,
            control,
            &mut |_| {},
            false,
            &Value::Null,
            None,
        )
        .map(|r| r.message)
    }
    fn answer_only_interruptible(
        &mut self,
        history: &[Value],
        control: &InterruptControl,
    ) -> Result<Value, String> {
        exchange(
            history,
            RequestKind::Answer,
            control,
            &mut |_| {},
            false,
            &Value::Null,
            None,
        )
        .map(|r| r.message)
    }
}
#[derive(Clone, Copy)]
enum RequestKind<'a> {
    Single,
    Answer,
    Resume,
    Turn(RetryOptions, Option<&'a RetryPatch>),
}
fn exchange(
    history: &[Value],
    kind: RequestKind<'_>,
    control: &InterruptControl,
    notify: &mut dyn FnMut(StreamEvent),
    preview: bool,
    options: &Value,
    scope: Option<&RepairScope>,
) -> Result<TurnReply, String> {
    match invoke(history, kind, control, notify, preview, options, scope)? {
        Attempt::Reply(reply) => Ok(*reply),
        Attempt::Failed(f) => Err(f.diagnostic()),
    }
}

fn invoke(
    history: &[Value],
    kind: RequestKind<'_>,
    control: &InterruptControl,
    notify: &mut dyn FnMut(StreamEvent),
    preview: bool,
    options: &Value,
    scope: Option<&RepairScope>,
) -> Result<Attempt, String> {
    if control.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    let fallback;
    let tools: &[Value] = match kind {
        RequestKind::Answer | RequestKind::Resume => &[],
        RequestKind::Turn(_, Some(patch)) if patch.tool_definitions().is_some() => {
            patch.tool_definitions().unwrap_or_default()
        }
        _ => {
            fallback = [crate::tools::todo_tool::schema()];
            &fallback
        }
    };
    let config = local_config();
    let mut effective;
    let request_options = if options.get("config").is_none()
        && config.is_object()
        && (options.is_object() || options.is_null())
    {
        effective = options.clone();
        let mut selected = serde_json::json!({});
        for (section, key) in [
            ("agent", "reasoning_overrides"),
            ("agent", "reasoning_effort"),
            ("agent", "service_tier"),
            ("model", "streaming"),
            ("openrouter", "min_coding_score"),
        ] {
            if let Some(v) = config[section].get(key) {
                selected[section][key] = v.clone()
            }
        }
        if let Some(v) = config.get("provider_routing") {
            selected["provider_routing"] = v.clone()
        }
        if selected.as_object().is_some_and(|o| !o.is_empty()) {
            effective["config"] = selected;
        }
        &effective
    } else {
        options
    };
    let (request, healed) =
        crate::agent::turn_api_request::prepare_request(history, tools, request_options, |body| {
            if let RequestKind::Turn(retry, patch) = kind {
                retry.apply(body, options);
                if let Some(patch) = patch {
                    patch.apply(body);
                }
            }
            Ok(())
        })?;
    let keys = active_keys(options);
    // Each response has a fresh preview filter. A continuation may begin
    // inside a private block opened by the preceding response, so only
    // expose its joined, filtered result.
    let preview = preview
        && !matches!(
            kind,
            RequestKind::Turn(
                RetryOptions {
                    output_cap: Some(_),
                    ..
                },
                _
            )
        );
    let structured = matches!(kind, RequestKind::Turn(_, Some(_)));
    let response = send(
        &request,
        control,
        notify,
        preview,
        keys.clone(),
        structured,
        (scope, healed, options, config),
    )?;
    let mut reply = match kind {
        RequestKind::Turn(_, Some(_)) => match Attempt::from_response(response, &request, options)?
        {
            Attempt::Reply(reply) => *reply,
            failure => return Ok(failure),
        },
        RequestKind::Resume
            if crate::agent::turn_response_check::reasoning_deadline_exceeded(&response) =>
        {
            TurnReply::from_response(response, &request, options)?
        }
        RequestKind::Turn(_, None) => TurnReply::from_response(response, &request, options)?,
        _ => {
            let usage = crate::agent::turn_usage::ResponseUsage::from_response(&response, options);
            TurnReply::measured(
                crate::agent::turn_response_check::assistant_choice(response)?,
                usage,
            )
        }
    };
    if crate::agent::chat_completion_helpers::has_route(options) {
        remember_carriers(&mut reply.message, &keys);
    }
    Ok(Attempt::Reply(Box::new(reply)))
}

// stdin is a single ordered stream. Never write another request while a
// cancelled reader still owns the old response, even across Agent instances.
// A cancelled stream reader still owns its outstanding reply. The gateway
// waits off the queue lock so callers can withdraw a waiting turn.
// Gateway stdin is a single process-lifetime pipe. Once its peer closes,
// queued work has no provider to claim it, even after the reader releases
// the lease. A malformed but complete frame does not close that channel.
static PEER_CLOSED: AtomicBool = AtomicBool::new(false);
static INPUT_BUSY: AtomicBool = AtomicBool::new(false);
static RELEASE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static RELEASED: std::sync::Condvar = std::sync::Condvar::new();
impl Stdio {
    pub(crate) fn peer_closed() -> bool {
        PEER_CLOSED.load(Ordering::Acquire)
    }
    pub(crate) fn input_pending() -> bool {
        INPUT_BUSY.load(Ordering::Acquire)
    }
    pub(crate) fn wait_for_input_release() {
        let guard = RELEASE_LOCK.lock().unwrap();
        drop(
            RELEASED
                .wait_while(guard, |_| Self::input_pending())
                .unwrap(),
        );
    }
}

struct InputLease(&'static AtomicBool);
impl InputLease {
    fn acquire(flag: &'static AtomicBool) -> Result<Self, String> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self(flag))
            .map_err(|_| "previous standard input response still pending".into())
    }
}
impl Drop for InputLease {
    fn drop(&mut self) {
        let _guard = RELEASE_LOCK.lock().unwrap();
        self.0.store(false, Ordering::Release);
        RELEASED.notify_all();
    }
}

fn send(
    request: &Value,
    control: &InterruptControl,
    notify: &mut dyn FnMut(StreamEvent),
    preview: bool,
    keys: CarrierKeys,
    structured: bool,
    (scope, count, options, config): (Option<&RepairScope>, usize, &Value, Value),
) -> Result<Value, String> {
    use crate::agent::chat_completion_helpers::{
        interruptible_streaming_api_call, local_stream_deadlines,
    };
    // A credential-free stdio replay can run without any home. An explicit
    // but invalid location must never silently disable pause enforcement.
    let user_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    if std::env::var_os("AMATERAS_HOME").is_some() || std::env::var_os(user_key).is_some() {
        crate::agent::estop::Boundary::new(crate::amateras_constants::get_amateras_home()?, None)
            .check()?;
    }
    let lease = InputLease::acquire(&INPUT_BUSY)?;
    let provider = options["provider"].as_str().unwrap_or_default();
    let overrides = &options["config"];
    let model = options["model"]
        .as_str()
        .or_else(|| request["model"].as_str());
    let env = std::collections::BTreeSet::new();
    let configured = |source| {
        crate::hermes_cli::timeouts::Timeouts {
            config: source,
            profile: &Value::Null,
            effective_user_config: source,
            provider,
            model,
            environment_keys: &env,
        }
        .get_provider_stale_timeout()
    };
    let deadlines = if let Some(stale) = configured(overrides).or_else(|| configured(&config)) {
        (
            stale,
            crate::agent::stream_max_lifetime::resolve_stream_max_lifetime(&config, Some(stale)),
        )
    } else {
        local_stream_deadlines(request, &config, |k| std::env::var(k).ok())
    };
    if control.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    if let Some(scope) = scope {
        let settings = if overrides["agent"]
            .get("sanitizer_heal_escalation_threshold")
            .is_some()
        {
            overrides
        } else {
            &config
        };
        if let Some(message) = scope.observe(count, settings) {
            notify(StreamEvent::Warning(message));
        }
    }
    let request = request.to_string();
    interruptible_streaming_api_call(control, deadlines, notify, move |progress| {
        let _lease = lease;
        let mut out = io::stdout().lock();
        writeln!(out, "{request}")
            .and_then(|_| out.flush())
            .map_err(|e| {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    PEER_CLOSED.store(true, Ordering::Release);
                }
                e.to_string()
            })?;
        drop(out);
        let mut input = io::stdin().lock();
        loop {
            match input.fill_buf() {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Ok([]) => {
                    PEER_CLOSED.store(true, Ordering::Release);
                    break;
                }
                Err(e) => {
                    PEER_CLOSED.store(true, Ordering::Release);
                    return Err(e.to_string());
                }
                Ok(_) => break,
            }
        }
        read_frames(&mut input, progress, preview, keys, structured)
    })
}
// Keep presentation state private to this reply. Never forward the original
// chunk, which also carries reasoning, signatures, tool arguments and usage.
#[derive(Default)]
struct Preview {
    think: crate::agent::think_scrubber::StreamingThinkScrubber,
    context: crate::agent::memory_context::StreamingContextScrubber,
    handoff: crate::agent::stream_delivery::HandoffStreamHold,
    pending: String,
    control: crate::agent::chat_completion_helpers::ControlPrefix,
    started: bool,
    tool_turn: bool,
}
impl Preview {
    fn feed(&mut self, text: &str, tools: Vec<String>, finished: bool) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if !self.tool_turn && (!text.is_empty() || finished) {
            let mut visible = self.think.preview(text);
            if finished {
                visible.push_str(&self.think.flush());
            }
            let mut visible = self.context.feed(&visible);
            if finished {
                visible.push_str(&self.context.flush());
            }
            let visible = self.handoff.feed(&visible);
            // Some providers echo a nested SSE error in content before
            // sending an error finish. Buffer a possible control prefix.
            self.pending.push_str(&visible);
            let timeout = !self.started
                && crate::agent::transports::chat_completions::router_timeout_shim_may_follow(
                    self.pending.trim_end(),
                );
            if !timeout && (finished || !self.possible_control()) {
                self.control = Default::default();
                let text = std::mem::take(&mut self.pending);
                let text = if self.started {
                    &text
                } else {
                    text.trim_start_matches('\n')
                };
                if !text.is_empty() {
                    self.started = true;
                    events.push(StreamEvent::Text(text.to_owned()));
                }
            }
        }
        self.tool_turn |= !tools.is_empty();
        events.extend(tools.into_iter().map(StreamEvent::ToolStarted));
        events
    }

    fn possible_control(&mut self) -> bool {
        !(self.started && self.pending.trim_start().starts_with(':'))
            && self.control.pending(&self.pending)
    }
    fn accepted_text(&mut self) -> Option<StreamEvent> {
        if self.tool_turn || self.pending.is_empty() {
            return None;
        }
        let text = std::mem::take(&mut self.pending);
        let visible = if self.started {
            text.as_str()
        } else {
            text.trim_start_matches('\n')
        };
        (!visible.is_empty()).then(|| StreamEvent::Text(visible.into()))
    }
}

#[cfg(test)]
fn read_response(input: &mut impl BufRead) -> Result<Value, String> {
    read_monitored(input, &|_| true, false)
}
// The producer may continue indefinitely after the caller has stopped.
// Keep ownership until the terminator, without assembling more JSON or
// charging discarded bytes against the next response.
fn discard_repeating_reply(input: &mut impl BufRead) -> io::Result<()> {
    let mut line = Vec::new();
    let mut done = false;
    let mut other_data = false;
    loop {
        line.clear();
        if input.take(8192).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            input.skip_until(b'\n')?;
            other_data = true;
            continue;
        }
        if line == b"\n" || line == b"\r\n" {
            if done && !other_data {
                return Ok(());
            }
            done = false;
            other_data = false;
            continue;
        }
        if let Some((key, value)) = std::str::from_utf8(&line)
            .ok()
            .and_then(|s| s.split_once(':'))
        {
            if key.trim().eq_ignore_ascii_case("data") && !value.trim().is_empty() {
                if !done && value.trim() == "[DONE]" {
                    done = true;
                } else {
                    other_data = true;
                }
            }
        }
    }
}

#[cfg(test)]
fn read_monitored(
    input: &mut impl BufRead,
    progress: &dyn Fn(ReaderUpdate) -> bool,
    enabled: bool,
) -> Result<Value, String> {
    read_with_carriers(input, progress, enabled, CarrierKeys::default())
}
#[cfg(test)]
fn read_with_carriers(
    input: &mut impl BufRead,
    progress: &dyn Fn(ReaderUpdate) -> bool,
    enabled: bool,
    keys: CarrierKeys,
) -> Result<Value, String> {
    read_frames(input, progress, enabled, keys, false)
}
fn read_frames(
    input: &mut impl BufRead,
    progress: &dyn Fn(ReaderUpdate) -> bool,
    enabled: bool,
    keys: CarrierKeys,
    structured: bool,
) -> Result<Value, String> {
    use crate::agent::chat_completion_helpers::{parse_provider_sse_events, ChatStream};
    // One byte of lookahead distinguishes an oversized response from a clean EOF.
    let mut reader = input.take(1_048_577);
    let mut frame = String::new();
    let mut stream = ChatStream::default();
    stream.carriers = StreamCarriers::new(keys);
    let mut preview = Preview::default();
    let mut first = true;
    let mut failure: Option<String> = None;
    let mut rejected: Option<Value> = None;
    let mut partial = false;
    let mut keepalive = false;
    let mut payload_seen = false;
    let terminated;
    loop {
        let offset = frame.len();
        let n = reader.read_line(&mut frame).map_err(|e| e.to_string())?;
        if reader.limit() == 0 || (first && n == 0) {
            return Err("missing or oversized response".into());
        }
        if first {
            first = false;
            if ![":", "event:", "data:", "id:", "retry:"]
                .iter()
                .any(|prefix| frame.starts_with(prefix))
            {
                return serde_json::from_str(&frame).map_err(|e| e.to_string());
            }
        }
        if n > 0 && !matches!(&frame[offset..], "\n" | "\r\n") {
            continue;
        }
        let mut done = false;
        for event in parse_provider_sse_events(&frame) {
            if done {
                return Err("unexpected frame after stream terminator".into());
            }
            if event["event"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("error"))
                || event["status_code"].as_u64().is_some_and(|v| v >= 400)
            {
                if failure.is_some() {
                    partial = true;
                }
                if failure.is_none() && structured {
                    let body = event["data"]
                        .as_str()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .unwrap_or(Value::Null);
                    if body.is_object() {
                        let mut error = body;
                        if error["error"].is_null() {
                            error["error"] = Value::Bool(true);
                        }
                        if event["status_code"].as_u64().is_some_and(|n| n >= 400) {
                            error["status_code"] = event["status_code"].clone();
                        }
                        rejected = Some(error);
                    }
                }
                failure.get_or_insert_with(|| "provider returned a stream error".into());
                continue;
            }
            let data = event["data"].as_str().unwrap_or_default().trim();
            if data.is_empty() {
                keepalive |= event["comments"].as_array().is_some_and(|v| !v.is_empty())
                    || matches!(event["event"].as_str(), Some("ping" | "keepalive"));
                continue;
            }
            if data == "[DONE]" {
                done = true;
                continue;
            }
            payload_seen = true;
            // Drain a failed reply to its own terminator so the next turn
            // cannot mistake its remaining chunks for a fresh answer.
            if let Some(error) = rejected.as_mut() {
                // Some servers send usage separately. Additional output or
                // malformed trailers make replay unsafe even after DONE.
                match serde_json::from_str::<Value>(data) {
                    Ok(v)
                        if v["usage"].is_object()
                            && v.as_object().is_some_and(|fields| {
                                fields.keys().all(|k| {
                                    matches!(
                                        k.as_str(),
                                        "id" | "object" | "model" | "created" | "usage" | "choices"
                                    )
                                })
                            })
                            && (v["choices"].is_null()
                                || v["choices"].as_array().is_some_and(Vec::is_empty)) =>
                    {
                        error["usage"] = v["usage"].clone()
                    }
                    _ => partial = true,
                }
            }
            if failure.is_none() {
                match serde_json::from_str::<Value>(data) {
                    Ok(chunk) => {
                        if structured
                            && (crate::agent::retry_utils::status_of(&chunk)
                                .is_some_and(|n| n >= 400)
                                || chunk["prompt_blocked"] == true
                                || matches!(chunk["status"].as_str(), Some("failed" | "cancelled")))
                        {
                            rejected = Some(chunk);
                            failure = Some("provider returned a stream error".into());
                            continue;
                        }
                        if chunk["error"].is_null()
                            && chunk["error_type"].is_null()
                            && chunk["error_message"].is_null()
                        {
                            if let Some(reading) =
                                crate::agent::local_prompt_progress::prompt_progress(&chunk)
                            {
                                let counts = serde_json::json!({"processed":reading["processed"],"time_ms":reading["time_ms"],"total":reading["total"]});
                                if !progress(ReaderUpdate::Reading(counts)) {
                                    failure = Some("turn interrupted".into())
                                }
                                continue;
                            }
                        }
                        let offset = stream.text.len();
                        let tools = stream.feed(&chunk);
                        if stream.runaway() {
                            // Return the error to the caller immediately. The reader
                            // retains the input lease while discarding the old reply.
                            progress(ReaderUpdate::Runaway);
                            if n != 0 {
                                let _ = discard_repeating_reply(reader.into_inner());
                            }
                            return Err(REPETITION_ERROR.into());
                        }
                        failure = stream.failure().map(stream_error);
                        if failure.is_some()
                            && structured
                            && (!chunk["error"].is_null()
                                || !chunk["error_type"].is_null()
                                || !chunk["error_message"].is_null())
                        {
                            rejected = Some(chunk.clone());
                        }
                        partial |= crate::agent::turn_api_error::has_partial(&chunk)
                            || !stream.text.is_empty()
                            || !stream.refusal.is_empty()
                            || stream.finish_reason.is_some();
                        if failure.is_none() && chunk["choices"][0].is_object() {
                            let events = if !enabled
                                || matches!(
                                    stream.finish_reason.as_deref(),
                                    Some("error" | "error_finish" | "content_filter")
                                ) {
                                Vec::new()
                            } else {
                                preview.feed(
                                    &stream.text[offset..],
                                    tools,
                                    stream.finish_reason.is_some(),
                                )
                            };
                            if !progress(ReaderUpdate::Progress(events)) {
                                failure = Some("turn interrupted".into());
                            }
                        }
                    }
                    Err(_) => failure = Some("invalid provider stream data".into()),
                }
            }
        }
        if done || n == 0 {
            terminated = done;
            break;
        }
        frame.clear();
    }
    if let Some(err) = failure {
        // Only a drained response owns a complete boundary. EOF, parse
        // failures and cancellation must not schedule a second request.
        if let Some(mut error) = rejected.filter(|_| terminated) {
            if error["usage"].is_null() {
                error["usage"] = stream.usage;
            }
            if error["model"].is_null() {
                error["model"] = stream.model.into();
            }
            error["_partial_stream"] = Value::Bool(partial || error["_partial_stream"] == true);
            return Ok(error);
        }
        return Err(err);
    }
    // EOF cannot prove ownership of the next request. Only a complete,
    // keepalive-only event stream may change channels without user output.
    if structured && terminated && keepalive && !payload_seen {
        return Ok(
            serde_json::json!({"error":{"code":"provider_stream_empty_frame",
            "message":"Empty provider keepalive stream."}}),
        );
    }
    let mut response = stream.finish().map_err(|e| stream_error(&e))?;
    if enabled
        && !matches!(
            response["choices"][0]["finish_reason"].as_str(),
            Some("error" | "error_finish" | "content_filter")
        )
    {
        if let Some(event) = preview.accepted_text() {
            if !progress(ReaderUpdate::Progress(vec![event])) {
                return Err("turn interrupted".into());
            }
        }
    }
    let scrub = crate::agent::redaction::exact_stream::ExactValueStreamScrubber::new(&[], &[])?;
    crate::agent::reasoning_summaries::redact_reasoning_fields(
        &mut response["choices"][0]["message"],
        &scrub,
    )?;
    Ok(response)
}

// The input can include credentials or private reasoning. Do not echo raw diagnostics.
fn stream_error(e: &crate::agent::chat_completion_helpers::ProviderStreamError) -> String {
    match e.status_code {
        Some(status) => format!("provider stream error (HTTP {status})"),
        None => "invalid or empty provider stream".into(),
    }
}

#[cfg(test)]
mod chat_wire_tests {
    use super::*;
    use crate::agent::turn_response_check::assistant_choice;
    use serde_json::json;
    fn result(text: &str) -> Result<Value, String> {
        assistant_choice(read_response(&mut text.as_bytes())?)
    }
    #[test]
    fn stream_then_json() {
        let mut input = concat!(
            ": keepalive\r\n\r\n",
            "data: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"日\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"本\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"completion_tokens\":2}}\n\ndata: [DONE]\n\n",
            "{\"role\":\"assistant\",\"content\":\"next\"}\n"
        )
        .as_bytes();
        let response = read_response(&mut input).unwrap();
        assert_eq!(response["usage"]["completion_tokens"], 2);
        assert_eq!(assistant_choice(response).unwrap()["content"], "日本");
        assert_eq!(read_response(&mut input).unwrap()["content"], "next");
        assert!(input.is_empty());
    }
    #[test]
    fn errors_are_not_answers() {
        for frame in [
            "event: error\ndata: private diagnostic\n\n",
            "data: {\"error_type\":422,\"error_message\":\"private diagnostic\"}\n\n",
            "data: private diagnostic\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"private diagnostic\"}}]}\n\n",
            "data: [DONE]\n\n",
        ] {
            assert!(!result(frame).unwrap_err().contains("private diagnostic"));
        }
        assert!(result("data: {\"choices\":[{\"delta\":{\"content\":\"Connect timeout, please try again later.\"},\"finish_reason\":\"stop\"}]}\n\n").is_err());
        assert!(result("data: {\"choices\":[{\"delta\":{\"refusal\":\"declined\"},\"finish_reason\":\"stop\"}]}\n\n").unwrap()["finish_reason"]=="content_filter");
    }
    #[test]
    fn entire_response_has_one_budget() {
        let input = format!(
            ": {}\n\n: {}\n\ndata: [DONE]\n\n",
            "a".repeat(524288),
            "b".repeat(524288)
        );
        assert!(result(&input).unwrap_err().contains("oversized"));
    }
    #[test]
    fn failed_stream_stops_at_terminator() {
        let mut text=concat!("data: bad\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"stale\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
"{\"role\":\"assistant\",\"content\":\"next\"}\n").as_bytes();
        assert!(read_response(&mut text).is_err());
        assert_eq!(read_response(&mut text).unwrap()["content"], "next");
    }
    #[test]
    fn unsigned_copies_are_masked() {
        let d = json!({"choices":[{"delta":{"content":"answer","reasoning":"field password: example","reasoning_details":[{"type":"reasoning.text","text":"field password: example"},{"type":"reasoning.summary","signature":"proof","summary":"field password: signed"}]},"finish_reason":"stop"}]});
        let m = result(&format!("data: {d}\n\n")).unwrap();
        assert_eq!(m["reasoning_content"], "field password: ***");
        assert_eq!(m["reasoning_details"][0]["text"], "field password: ***");
        assert_eq!(
            m["reasoning_details"][1]["summary"],
            "field password: signed"
        );
    }
    #[test]
    fn split_calls_require_confirmation() {
        let a = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"t","function":{"name":"todo_list","arguments":"{\"todos\":"}}]}}]});
        let b = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"[]}"}}]}}]});
        let f = json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]});
        let chunks = format!("data: {a}\n\ndata: {b}\n\n");
        assert!(result(&chunks).is_err());
        let finished = format!("{chunks}data: {f}\n\n");
        let m = result(&finished).unwrap();
        assert_eq!(
            m["tool_calls"][0]["function"]["arguments"],
            "{\"todos\":[]}"
        );
        assert!(result(&format!("{finished}data: {a}\n\n")).is_err());
        assert!(result(&format!("{chunks}data: invalid\n\ndata: {f}\n\n")).is_err());
    }
}

#[cfg(test)]
mod stream_wait_tests {
    use super::*;
    use crate::agent::chat_completion_helpers::interruptible_streaming_api_call;
    use std::{
        sync::{mpsc, Arc},
        time::Duration,
    };
    #[test]
    fn blocked_reader_keeps_lease_and_discards_late_reply() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let control = Arc::new(InterruptControl::default());
        let stop = control.clone();
        let (release, blocked) = mpsc::channel();
        let (done, drained) = mpsc::channel();
        let lease = InputLease::acquire(&BUSY).unwrap();
        let result =
            interruptible_streaming_api_call(&control, (10., 0.), &mut |_| {}, move |progress| {
                stop.request(None, true, None, None);
                blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                let accepted = progress(ReaderUpdate::Progress(vec![StreamEvent::Text(
                    "late".into(),
                )]));
                drop(lease);
                done.send(accepted).unwrap();
                Ok(serde_json::json!({"role":"assistant","content":"late"}))
            });
        assert_eq!(result, Err("turn interrupted".into()));
        assert!(InputLease::acquire(&BUSY).is_err());
        release.send(()).unwrap();
        assert!(!drained.recv_timeout(Duration::from_secs(5)).unwrap());
        let _next = InputLease::acquire(&BUSY).unwrap();
        assert_eq!(
            interruptible_streaming_api_call(
                &InterruptControl::default(),
                (10., 0.),
                &mut |_| {},
                move |_| Ok(Value::from("next"))
            )
            .unwrap(),
            "next"
        );
    }
    #[test]
    fn heartbeat_and_usage_do_not_extend_deadline() {
        let input=concat!(": ping\n\ndata: {\"choices\":[],\"usage\":{\"completion_tokens\":2}}\n\n",
"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
        let seen = std::cell::Cell::new(0);
        let r = read_monitored(
            &mut input.as_bytes(),
            &|_| {
                seen.set(seen.get() + 1);
                true
            },
            false,
        )
        .unwrap();
        assert_eq!(seen.get(), 1);
        assert_eq!(r["usage"]["completion_tokens"], 2);
        let both = format!("{input}{{\"role\":\"assistant\",\"content\":\"next\"}}\n").into_bytes();
        let mut reader = both.as_slice();
        assert!(read_monitored(&mut reader, &|_| false, false).is_err());
        assert_eq!(read_response(&mut reader).unwrap()["content"], "next");
    }
}

#[cfg(test)]
mod preview_tests {
    use super::{
        read_monitored, Preview,
        StreamEvent::{self, *},
    };
    use serde_json::{json, Value};
    use std::cell::RefCell;

    fn collect(chunks: &[Value]) -> (Vec<StreamEvent>, Result<Value, String>) {
        let mut input = String::new();
        for chunk in chunks {
            input.push_str(&format!("data: {chunk}\n\n"));
        }
        input.push_str("data: [DONE]\n\n");
        let events = RefCell::new(Vec::new());
        let result = read_monitored(
            &mut input.as_bytes(),
            &|e| {
                if let super::ReaderUpdate::Progress(events_in) = e {
                    events.borrow_mut().extend(events_in);
                }
                true
            },
            true,
        );
        (events.into_inner(), result)
    }

    #[test]
    fn split_private_spans_and_leading_newlines() {
        let mut p = Preview::default();
        let mut visible = Vec::new();
        for s in [
            "\n\nあ<th",
            "ink>private",
            "</think>い\n",
            "<memory-con",
            "text>\nprivate\n</memory-context>",
            "う",
        ] {
            visible.extend(p.feed(s, vec![], false));
        }
        assert_eq!(
            visible,
            [Text("あ".into()), Text("い\n".into()), Text("う".into())]
        );
    }

    #[test]
    fn suppress_handoff_and_unclosed_reasoning() {
        let mut p = Preview::default();
        assert!(p.feed("[CONTEXT COM", vec![], false).is_empty());
        assert!(p
            .feed("PACTION — REFERENCE ONLY]\nprivate", vec![], true)
            .is_empty());
        let mut p = Preview::default();
        assert!(p.feed("<think>private", vec![], true).is_empty());
    }

    #[test]
    fn ordinary_colon_and_partial_tag_survive() {
        let mut p = Preview::default();
        assert_eq!(p.feed("Example", vec![], false), [Text("Example".into())]);
        assert_eq!(p.feed(":", vec![], false), [Text(":".into())]);
        assert_eq!(p.feed(" ok<", vec![], false), [Text(" ok".into())]);
        assert_eq!(p.feed("", vec![], true), [Text("<".into())]);
    }

    #[test]
    fn hidden_fields_are_not_text_events() {
        let (events, result) = collect(&[
            json!({"choices":[{"delta":{"content":"private","extra_content":{"google":{"thought":true}}}}]}),
            json!({"choices":[{"delta":{"reasoning_content":"secret","content":"日本"}}]}),
            json!({"choices":[{"delta":{"content":"語"},"finish_reason":"stop"}]}),
            json!({"usage":{"total_tokens":42},"choices":[]}),
        ]);
        assert_eq!(events, [Text("日本".into()), Text("語".into())]);
        assert_eq!(
            result.unwrap()["choices"][0]["message"]["content"],
            "日本語"
        );
    }

    #[test]
    fn tool_names_once_per_call_without_arguments_or_trailing_text() {
        let (events, result) = collect(&[
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"todo_list","arguments":"{"}}]}}]}),
            json!({"choices":[{"delta":{"content":"hidden","tool_calls":[{"index":0,"function":{"name":"todo_list","arguments":"\"secret\":1}"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":1,"id":"b","function":{"name":"todo_list","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}),
        ]);
        assert_eq!(
            events,
            [
                ToolStarted("todo_list".into()),
                ToolStarted("todo_list".into())
            ]
        );
        assert_eq!(
            result.unwrap()["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"],
            "{\"secret\":1}"
        );
    }

    #[test]
    fn split_timeout_preview() {
        for body in [
            "Connect timeout, please try again later.",
            "  Connect timeout, please try again later. \n",
        ] {
            for i in 1..body.len() {
                let (events, result) = collect(&[
                    json!({"choices":[{"delta":{"content":&body[..i]}}]}),
                    json!({"choices":[{"delta":{"content":&body[i..]},"finish_reason":"stop"}]}),
                ]);
                assert!(result.is_err());
                assert!(events.is_empty(), "{events:?}");
            }
        }
        let (events, result) = collect(&[
            json!({"choices":[{"delta":{"content":"Connect timeout, please try again later."},"finish_reason":"stop"}]}),
            json!({"choices":[],"usage":{"completion_tokens":5}}),
        ]);
        assert!(result.is_ok());
        assert_eq!(
            events,
            [Text("Connect timeout, please try again later.".into())]
        );
    }
    #[test]
    fn multiline_control_preview() {
        let mut p = Preview::default();
        for part in [
            "Ev",
            "ent ",
            " : test\r",
            "\nDa",
            "ta: example\n",
            "retry: 100\n",
        ] {
            assert!(p.feed(part, vec![], false).is_empty())
        }
        assert_eq!(
            p.feed("ordinary text", vec![], false),
            [Text(
                "Event  : test\r\nData: example\nretry: 100\nordinary text".into()
            )]
        );
        let mut p = Preview::default();
        assert!(p.feed("Con", vec![], false).is_empty());
        assert_eq!(p.feed("text", vec![], false), [Text("Context".into())]);
    }
    #[test]
    fn nested_provider_error_is_not_previewed() {
        let (events, result) = collect(&[
            json!({"choices":[{"delta":{"content":"da"}}]}),
            json!({"choices":[{"delta":{"content":"ta: private"}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"error"}]}),
        ]);
        assert!(events.is_empty() && result.is_err());
        let (events, result) = collect(&[
            json!({"choices":[{"delta":{"content":"data: example"},"finish_reason":"stop"}]}),
        ]);
        assert!(result.is_ok());
        assert_eq!(events, [Text("data: example".into())]);
    }

    #[test]
    fn invalid_frame_never_emits_its_text_or_names() {
        let (events, result) = collect(&[
            json!({"choices":[{"delta":{"content":"bad","tool_calls":[{"function":{"name":"x"}},{"index":100}]}}]}),
        ]);
        assert!(result.is_err());
        assert!(events.is_empty());
    }
}

#[cfg(test)]
mod repetition_tests {
    use super::*;
    use crate::agent::chat_completion_helpers::interruptible_streaming_api_call;
    use serde_json::json;
    use std::{cell::Cell, sync::mpsc, time::Duration};

    #[test]
    fn discard_oversized_remainder_before_accepting_next_reply() {
        let first = json!({"choices":[{"delta":{"content":"x".repeat(16000),"tool_calls":[{"function":{"name":"todo_list","arguments":"{}"}}]}}]});
        let raw=format!("data: {first}\n\ndata: {}\n\ndata: invalid\ndata: [DONE]\n\n:ping\r\ndata: [DONE]\r\n\r\n{{\"role\":\"assistant\",\"content\":\"next\"}}\n","z".repeat(1_100_000));
        let mut input = raw.as_bytes();
        let cuts = Cell::new(0);
        let result = read_monitored(
            &mut input,
            &|event| {
                assert!(matches!(event, ReaderUpdate::Runaway));
                cuts.set(cuts.get() + 1);
                true
            },
            true,
        );
        assert_eq!(result, Err(REPETITION_ERROR.into()));
        assert_eq!(cuts.get(), 1);
        assert_eq!(read_response(&mut input).unwrap()["content"], "next");
    }

    #[test]
    fn notify_before_the_reader_finishes_draining() {
        let (release, wait) = mpsc::channel();
        let (done, drained) = mpsc::channel();
        let result = interruptible_streaming_api_call(
            &InterruptControl::default(),
            (10., 0.),
            &mut |_| panic!("no preview"),
            move |notify| {
                assert!(notify(ReaderUpdate::Runaway));
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                done.send(()).unwrap();
                Ok(json!("late"))
            },
        );
        assert_eq!(result, Err(REPETITION_ERROR.into()));
        release.send(()).unwrap();
        drained.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn provider_error_code_cannot_trigger_local_cut() {
        let mut input =
            b"data: {\"error\":{\"code\":\"runaway_repetition\"}}\n\ndata: [DONE]\n\n".as_slice();
        let result = read_monitored(&mut input, &|_| panic!("unexpected progress"), true);
        assert_eq!(result, Err("invalid or empty provider stream".into()));
    }
}

#[cfg(test)]
mod routed_history_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn streamed_fields_replay_latest_blob_and_joined_text() {
        let opts = json!({"model":"m","profile":{"message_carrier_opaque":"trace_blob","message_carrier_text":"trace_text"}});
        let keys = active_keys(&opts);
        let input=concat!(
        "data: {\"choices\":[{\"delta\":{\"trace_blob\":\"first\",\"trace_text\":\"one\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"answer\",\"model_extra\":{\"trace_blob\":\"last\",\"trace_text\":\"two\"}},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n");
        let shown = std::cell::RefCell::new(Vec::new());
        let response = read_with_carriers(
            &mut input.as_bytes(),
            &|event| {
                if let ReaderUpdate::Progress(events) = event {
                    shown.borrow_mut().extend(events);
                }
                true
            },
            true,
            keys.clone(),
        )
        .unwrap();
        assert_eq!(shown.into_inner(), [StreamEvent::Text("answer".into())]);
        let mut row = crate::agent::turn_response_check::assistant_choice(response).unwrap();
        remember_carriers(&mut row, &keys);
        assert_eq!(row["reasoning_details"][0]["trace_blob"], "last");
        let wire = crate::agent::turn_api_request::build_api_request(&[row], &[], &opts).unwrap();
        assert_eq!(wire["messages"][0]["trace_text"], "onetwo");
        assert_eq!(wire["messages"][0]["trace_blob"], "last");
        assert!(wire["messages"][0].get("reasoning_details").is_none());
    }
}

#[cfg(test)]
mod repair_event_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn refused_request_does_not_count() {
        let monitor = HealMonitor::default();
        let mut p = Stdio::with_heal_monitor(
            json!({"session_id":"refused","model":""}),
            monitor.clone(),
            |_| panic!("unexpected event"),
        );
        let rows = [
            json!({"role":"assistant","content":""}),
            json!({"role":"user","content":"next"}),
        ];
        assert_eq!(p.complete(&rows).unwrap_err(), "invalid model");
        assert!(monitor.get_sanitizer_heal_stats("refused").is_none());
    }
    #[test]
    fn shared_scope_retains_notice_across_provider_recreation() {
        let monitor = HealMonitor::default();
        let new_provider =
            || Stdio::with_heal_monitor(json!({"session_id":"s"}), monitor.clone(), |_| {});
        for i in 1..=5 {
            let notice = new_provider()
                .repair_scope_mut()
                .unwrap()
                .observe(1, &Value::Null);
            assert_eq!(notice.is_some(), i == 3);
        }
        assert_eq!(
            monitor.get_sanitizer_heal_stats("s").unwrap().heal_events,
            5
        );
    }
    #[test]
    fn warning_is_distinct_from_preview_and_wait() {
        let mut events = vec![];
        let mut p = Stdio::with_stream_events(|event| events.push(event));
        p.session_warning("notice".into());
        drop(p);
        assert_eq!(events, [StreamEvent::Warning("notice".into())]);
    }
    #[test]
    fn wait_only_subscriber_does_not_receive_model_text_or_warnings() {
        let mut p = Stdio::with_wait_notices(|_| panic!("unexpected status"));
        p.session_warning("notice".into());
    }
}

#[cfg(test)]
mod provider_stream_tests {
    use super::*;
    use serde_json::json;
    fn read(input: &str) -> Result<Value, String> {
        read_frames(
            &mut input.as_bytes(),
            &|_| true,
            true,
            CarrierKeys::default(),
            true,
        )
    }
    const ERROR:&str="event: error\ndata: {\"status_code\":503,\"message\":\"private\",\"usage\":{\"prompt_tokens\":5}}\n\n";
    const END: &str = "data: [DONE]\n\n";
    #[test]
    fn stream_boundary_keepalive_only_requires_done() {
        assert!(read(": ping\n\n").is_err());
        assert!(read(END).is_err());
        for frame in [": ping\n\n", "event: ping\r\n\r\n"] {
            let error = read(&format!("{frame}{END}")).unwrap();
            assert_eq!(error["error"]["code"], "provider_stream_empty_frame");
        }
    }
    #[test]
    fn stream_boundary_keepalive_then_output() {
        let data = json!({"choices":[{"delta":{"content":"yes"},"finish_reason":"stop"}]});
        let v = read(&format!(": ping\n\ndata: {data}\n\n{END}")).unwrap();
        assert_eq!(v["choices"][0]["message"]["content"], "yes");
    }
    #[test]
    fn stream_boundary_preserve_partial_marker() {
        let v = read(&format!(
            "data: {{\"status_code\":422,\"_partial_stream\":true}}\n\n{END}"
        ))
        .unwrap();
        assert_eq!(v["_partial_stream"], true);
    }
    #[test]
    fn consumes_only_one_response() {
        let input = format!("{ERROR}{END}{{\"role\":\"assistant\",\"content\":\"next\"}}\n");
        let mut input = input.as_bytes();
        let mut take =
            || read_frames(&mut input, &|_| true, true, CarrierKeys::default(), true).unwrap();
        let v = take();
        assert_eq!(v["status_code"], 503);
        assert_eq!(v["usage"]["prompt_tokens"], 5);
        assert_eq!(v["_partial_stream"], false);
        assert_eq!(take()["content"], "next");
    }
    #[test]
    fn strict_transport_does_not_schedule() {
        let input = format!("{ERROR}{END}");
        assert!(read_frames(
            &mut input.as_bytes(),
            &|_| true,
            true,
            CarrierKeys::default(),
            false
        )
        .is_err());
        for input in [
            ERROR,
            "event: error\ndata: bad\n\ndata: [DONE]\n\n",
            "data: bad\n\ndata: [DONE]\n\n",
        ] {
            assert!(read(input).is_err(), "{input}");
        }
    }
    #[test]
    fn separate_usage_only_trailer() {
        let body = json!({"error":{"code":"server_error","message":"private"}});
        let trailer = json!({"choices":[],"usage":{"completion_tokens":9}});
        for event in ["", "event: error\n"] {
            let v = read(&format!("{event}data: {body}\n\ndata: {trailer}\n\n{END}")).unwrap();
            assert_eq!(v["usage"], trailer["usage"]);
            assert_eq!(v["_partial_stream"], false);
            assert_eq!(v["error"], body["error"]);
        }
    }
    #[test]
    fn unexpected_trailers_disable_replay() {
        for extra in [
            "data: garbage\n\n",
            "data: {\"choices\":[{}],\"usage\":{}}\n\n",
            "data: {\"usage\":{},\"content\":\"x\"}\n\n",
            ERROR,
        ] {
            let v = read(&format!("{ERROR}{extra}{END}")).unwrap();
            assert_eq!(v["_partial_stream"], true, "{extra}");
        }
    }
    #[test]
    fn preceding_content_disables_replay() {
        for delta in [
            json!({"content":"hello"}),
            json!({"tool_calls":[{"index":0,"id":"call"}]}),
            json!({"refusal":"no"}),
            json!({"reasoning_content":"thinking"}),
        ] {
            let chunk = json!({"choices":[{"index":0,"delta":delta}]});
            let v = read(&format!("data: {chunk}\n\n{ERROR}{END}")).unwrap();
            assert_eq!(v["_partial_stream"], true, "{delta}");
        }
    }
    #[test]
    fn malformed_delta_precedes_retryable_status() {
        let chunk = serde_json::json!({"choices":[{"delta":{"function_call":{"name":"todo"}}}]});
        assert_eq!(
            read(&format!("data: {chunk}\n\n{ERROR}{END}")).unwrap_err(),
            "invalid or empty provider stream"
        );
    }
    #[test]
    fn provider_boundary_stream_status_without_error_object() {
        for chunk in [
            json!({"status_code":503,"retry_after":7}),
            json!({"status":"cancelled"}),
            json!({"status":"failed","error":{"code":"server_error"}}),
            json!({"prompt_blocked":true,"choices":[]}),
        ] {
            let v = read(&format!("data: {chunk}\n\n{END}")).unwrap();
            assert_eq!(v["_partial_stream"], false);
            assert!(matches!(
                Attempt::from_response(v, &Value::Null, &Value::Null),
                Ok(Attempt::Failed(_))
            ));
        }
    }
    #[test]
    fn provider_boundary_final_choice_blocks_replay() {
        let v = read(&format!(
            "data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n{ERROR}{END}"
        ))
        .unwrap();
        assert_eq!(v["_partial_stream"], true);
    }
    #[test]
    fn cancelled_read_cannot_become_replay() {
        let input =
            format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"x\"}}}}]}}\n\n{ERROR}{END}");
        assert!(read_frames(
            &mut input.as_bytes(),
            &|_| false,
            true,
            CarrierKeys::default(),
            true
        )
        .is_err());
    }
}

#[cfg(test)]
mod prompt_reading_tests {
    use super::{read_monitored, ReaderUpdate};
    use std::cell::RefCell;
    #[test]
    fn prompt_frame_is_not_an_answer_or_replay_evidence() {
        let mut frames=concat!(
"data: {\"prompt_progress\":{\"processed\":5,\"total\":10},\"choices\":[{\"delta\":{}}]}\n\n",
"data: {\"prompt_progress\":{\"processed\":10,\"total\":10},\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
"data: [DONE]\n\n").as_bytes();
        let seen = RefCell::new(Vec::new());
        let value = read_monitored(
            &mut frames,
            &|event| {
                if let ReaderUpdate::Reading(p) = event {
                    seen.borrow_mut().push(p["processed"].clone())
                }
                true
            },
            true,
        )
        .unwrap();
        assert_eq!(*seen.borrow(), vec![serde_json::json!(5)]);
        assert_eq!(value["choices"][0]["message"]["content"], "ok");
    }
}
