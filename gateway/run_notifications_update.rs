//! Read-only update observer. Marker ownership and cleanup belong to the host.
use super::{run_shutdown_home_notice::Target, stream_consumer_redact::redact_to_fixpoint};
use crate::{cron::jobs_time::parse_aware, utils::text::strip_ansi};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const WATCH_TIMEOUT: f64 = 1800.;
pub const MAX_ADAPTER_WAIT: f64 = 3600.;
pub const POLL_INTERVAL: f64 = 2.;
pub const STREAM_INTERVAL: f64 = 4.;

pub struct UpdatePaths {
    pub pending: PathBuf,
    pub claimed: PathBuf,
    pub output: PathBuf,
    pub exit_code: PathBuf,
    pub prompt: PathBuf,
    pub response: PathBuf,
}
impl UpdatePaths {
    pub fn new(home: &Path) -> Self {
        Self {
            pending: home.join(".update_pending.json"),
            claimed: home.join(".update_pending.claimed.json"),
            output: home.join(".update_output.txt"),
            exit_code: home.join(".update_exit_code"),
            prompt: home.join(".update_prompt.json"),
            response: home.join(".update_response"),
        }
    }
    pub fn any_pending(&self) -> bool {
        self.pending.exists() || self.claimed.exists()
    }
    pub fn in_flight(&self, epoch: f64) -> bool {
        !self.exit_code.exists()
            && [&self.pending, &self.claimed].iter().any(|p| {
                read_marker(p)
                    .and_then(|(_, d)| marker_age_seconds(&d, epoch))
                    .is_some_and(|age| age < WATCH_TIMEOUT)
            })
    }
    pub fn exit_status(&self) -> Option<i32> {
        let s = fs::read_to_string(&self.exit_code).ok()?;
        Some(s.trim_start_matches('\u{feff}').trim().parse().unwrap_or(1))
    }
}
pub(super) fn read_marker(p: &Path) -> Option<(String, Value)> {
    let raw = fs::read_to_string(p).ok()?;
    let d: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    d.is_object().then_some((raw, d))
}
pub(super) fn file_age(p: &Path, epoch: f64) -> Option<f64> {
    Some(
        epoch
            - p.metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs_f64(),
    )
}
pub fn marker_age_seconds(data: &Value, epoch: f64) -> Option<f64> {
    Some(epoch - parse_aware(data["timestamp"].as_str()?.trim())?)
}
fn field(data: &Value, k: &str) -> Option<String> {
    match &data[k] {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
pub fn marker_profile(data: &Value, resolve: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    field(data, "profile").or_else(|| {
        let parts: Vec<_> = data["session_key"].as_str()?.split(':').collect();
        if parts.len() >= 5 && parts[0] == "agent" && !matches!(parts[1], "" | "main") {
            resolve(parts[1])
        } else {
            None
        }
    })
}
pub fn target(
    data: &Value,
    update: bool,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> Option<Target> {
    let profile = if update {
        field(data, "transport_profile")
    } else {
        None
    }
    .or_else(|| marker_profile(data, resolve));
    if profile.is_none() {
        let parts: Vec<_> = data["session_key"]
            .as_str()
            .unwrap_or("")
            .split(':')
            .collect();
        if parts.len() >= 5 && parts[0] == "agent" && !matches!(parts[1], "" | "main") {
            return None;
        }
    }
    Some(Target {
        profile,
        platform: field(data, "platform")?,
        chat_id: field(data, "chat_id")?,
        thread_id: field(data, "thread_id"),
    })
}
pub fn marker_metadata(d: &Value) -> Value {
    let mut m = json!({"non_conversational":true});
    for (input, key) in [
        ("thread_id", "thread_id"),
        ("chat_type", "chat_type"),
        ("message_id", "reply_to_message_id"),
    ] {
        if let Some(v) = field(d, input) {
            m[key] = json!(v);
        }
    }
    m
}
pub fn output_tail(s: &str, n: usize) -> String {
    let length = s.chars().count();
    if length <= n {
        s.to_string()
    } else {
        format!("…{}", s.chars().skip(length - n).collect::<String>())
    }
}
pub fn read_output_since(path: &Path, offset: usize) -> (String, usize) {
    let Ok(data) = fs::read(path) else {
        return (String::new(), offset);
    };
    let text = String::from_utf8_lossy(data.get(offset..).unwrap_or_default()).into_owned();
    (text, data.len())
}
pub struct UpdateNotice {
    pub destination: Target,
    pub metadata: Value,
    pub session_key: String,
    pub payload: Value,
}
pub enum UpdateDecision {
    Wait,
    Expired,
    Notice(UpdateNotice),
}
pub struct Watch {
    marker: Option<(PathBuf, String)>,
    started: f64,
    last_stream: f64,
    offset: usize,
    buffer: String,
    pub prompt_pending: bool,
    pub finished: bool,
}
impl Watch {
    pub fn new(now: f64) -> Self {
        Self {
            marker: None,
            started: now,
            last_stream: now,
            offset: 0,
            buffer: String::new(),
            prompt_pending: false,
            finished: false,
        }
    }
    pub fn owns_marker(&self) -> bool {
        self.marker
            .as_ref()
            .is_some_and(|(p, raw)| fs::read_to_string(p).is_ok_and(|r| r == *raw))
    }
    pub fn poll(
        &mut self,
        paths: &UpdatePaths,
        now: f64,
        epoch: f64,
        resolve: &dyn Fn(&str) -> Option<String>,
        authorized: &dyn Fn(&Target) -> bool,
        redact: &dyn Fn(&str) -> String,
    ) -> UpdateDecision {
        if self.finished {
            return UpdateDecision::Wait;
        }
        let Some((path, raw, d, destination)) =
            [&paths.pending, &paths.claimed].into_iter().find_map(|p| {
                let (raw, d) = read_marker(p)?;
                let t = target(&d, true, resolve)?;
                Some((p, raw, d, t))
            })
        else {
            return UpdateDecision::Wait;
        };
        if self.marker.as_ref().is_some_and(|(_, prior)| prior != &raw) {
            return UpdateDecision::Wait;
        }
        self.marker = Some((path.clone(), raw));
        let code = paths.exit_status();
        let timed_out = now - self.started >= WATCH_TIMEOUT;
        if !authorized(&destination) {
            if (code.is_some() || timed_out)
                && marker_age_seconds(&d, epoch)
                    .or_else(|| file_age(path, epoch))
                    .is_some_and(|s| s > MAX_ADAPTER_WAIT)
            {
                self.finished = true;
                return UpdateDecision::Expired;
            }
            return UpdateDecision::Wait;
        }
        let session_key = field(&d, "session_key")
            .unwrap_or_else(|| format!("{}:{}", destination.platform, destination.chat_id));
        let clean = |s: &str| redact_to_fixpoint(strip_ansi(s).trim(), redact);
        let payload = if let Some(status) = code {
            let (output, _) = read_output_since(&paths.output, 0);
            let success = status == 0;
            self.finished = true;
            json!({"key":if success{"gateway.update.finished_success"}else{"gateway.update.failed_notice"},
                "exit_code":status,"tail":output_tail(&clean(&output),if success{3500}else{800})})
        } else if timed_out {
            self.finished = true;
            json!({"key":"gateway.update.timed_out"})
        } else {
            let (delta, next) = read_output_since(&paths.output, self.offset);
            self.offset = next;
            self.buffer.push_str(&delta);
            if let Some((_, prompt)) = read_marker(&paths.prompt)
                .filter(|(_, p)| !self.prompt_pending && field(p, "prompt").is_some())
            {
                self.prompt_pending = true;
                json!({"key":"gateway.update.prompt","prompt":clean(prompt["prompt"].as_str().unwrap_or("")),
                    "default":clean(prompt["default"].as_str().unwrap_or(""))})
            } else if now - self.last_stream >= STREAM_INTERVAL && !self.buffer.trim().is_empty() {
                self.last_stream = now;
                json!({"output":clean(&std::mem::take(&mut self.buffer))})
            } else {
                return UpdateDecision::Wait;
            }
        };
        if !self.owns_marker() {
            return UpdateDecision::Wait;
        }
        UpdateDecision::Notice(UpdateNotice {
            destination,
            metadata: marker_metadata(&d),
            session_key,
            payload,
        })
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        chat_type,
        message_id,
        profile || "",
        thread_id,
        timestamp || "",
        transport_profile || "",
    }
}

pub const UPDATE_NOTIFY_MAX_ADAPTER_WAIT_SECONDS: f64 = 3600.0;
pub const UPDATE_WATCH_TIMEOUT_SECONDS: f64 = 1800.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    PromptData {
        default_field ["default"] => "",
        prompt => "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        session_key || "",
    }
    Pending {
        chat_id,
        platform,
        session_key,
    }
}

crate::native::inputs::normalized! {
    Data {
        profile_strip ["profile"] trim true true => "",
        timestamp_strip ["timestamp"] trim true true => "",
        transport_profile_strip ["transport_profile"] trim true true => "",
    }
}
