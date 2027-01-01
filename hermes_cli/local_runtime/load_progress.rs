//! One explicit, host-owned SSE subscription per runtime. No automatic polling.
use super::endpoint::{managed_get_json, state_endpoint, RuntimeHost};
use super::recovery::Process;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Instant};
pub const RECONNECT_DELAY_S: f64 = 3.;
pub const STALE_ENTRY_TTL_S: f64 = 120.;
fn pct(x: f64) -> u8 {
    (x * 100.).round_ties_even().clamp(0., 100.) as u8
}
pub fn composite_percent(stages: &[&str], current: &str, value: f64) -> u8 {
    if stages.len() < 2 || !stages.contains(&current) {
        return pct(value);
    }
    let extras = stages.iter().filter(|&&s| s != "text_model").count();
    let extra_share = if extras > 0 {
        (1. - 0.85) / extras as f64
    } else {
        0.
    };
    let mut offset = 0.;
    for &stage in stages {
        let share = if stage == "text_model" {
            0.85
        } else {
            extra_share
        };
        if stage == current {
            return pct(offset + share * value);
        }
        offset += share;
    }
    pct(value)
}
#[derive(Default)]
struct Entry {
    stage: String,
    value: f64,
    percent: u8,
    ts: f64,
}
#[derive(Default)]
pub struct LoadProgress {
    snapshot: BTreeMap<String, Entry>,
    buffer: Vec<u8>,
    skip: bool,
}
impl LoadProgress {
    pub fn apply_event(&mut self, model: &str, event: &str, data: &Value, now: f64) {
        let load = matches!(event, "status_change" | "model_status");
        if load && data["status"] == "loading" {
            let p = &data["progress"];
            let e = self.snapshot.entry(model.into()).or_default();
            e.ts = now;
            if let (Some(current), Some(value)) = (
                p["current"].as_str().filter(|s| !s.is_empty()),
                p["value"].as_f64(),
            ) {
                let stages: Vec<_> = p["stages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                e.stage = current.into();
                e.value = value;
                e.percent = composite_percent(&stages, current, value);
            }
        } else if (load || event == "model_remove") && data["status"] != "loading" {
            self.snapshot.remove(model);
        }
    }
    pub fn feed(&mut self, chunk: &[u8], now: f64) {
        for &b in chunk {
            if b != b'\n' {
                if self.buffer.len() >= 1024 * 1024 {
                    self.skip = true;
                    self.buffer.clear();
                }
                if !self.skip {
                    self.buffer.push(b);
                }
                continue;
            }
            if self.skip {
                self.skip = false;
                continue;
            }
            let line = std::mem::take(&mut self.buffer);
            let text = String::from_utf8_lossy(&line);
            if let Some(raw) = text.trim().strip_prefix("data:") {
                if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
                    self.apply_event(
                        v["model"].as_str().unwrap_or_default(),
                        v["event"].as_str().unwrap_or_default(),
                        &v["data"],
                        now,
                    );
                }
            }
        }
    }
    pub fn clear_snapshot(&mut self) {
        self.snapshot.clear();
        self.buffer.clear();
        self.skip = false;
    }
    pub fn get_loading_progress(&self, now: f64) -> Value {
        Value::Object(
            self.snapshot
                .iter()
                .filter(|(_, e)| now - e.ts < STALE_ENTRY_TTL_S)
                .map(|(model, e)| {
                    (
                        model.clone(),
                        json!({"stage":e.stage,"value":e.value,"percent":e.percent}),
                    )
                })
                .collect(),
        )
    }
}
pub trait ProgressHost: RuntimeHost {
    /// Bind the stream to this verified process and return on EOF, cancellation or timeout.
    fn stream_models(
        &mut self,
        process: &Process,
        port: u16,
        timeout_seconds: u64,
        on_chunk: &mut dyn FnMut(&[u8]),
    );
}
pub fn watch_once(host: &mut impl ProgressHost, mut publish: impl FnMut(Value)) {
    let mut state = LoadProgress::default();
    let start = Instant::now();
    if let Some(ep) = state_endpoint(host) {
        if host.approved(ep.port, "/models/sse") && state_endpoint(host).as_ref() == Some(&ep) {
            if let Some(p) = ep.process {
                host.stream_models(&p, ep.port, 60, &mut |chunk| {
                    let now = start.elapsed().as_secs_f64();
                    state.feed(chunk, now);
                    publish(state.get_loading_progress(now));
                });
            }
        }
    }
    state.clear_snapshot();
    publish(json!({}));
}
pub fn prefill_progress(slots: &Value) -> Option<Value> {
    let best = slots
        .as_array()?
        .iter()
        .filter(|s| s["is_processing"] == true)
        .filter_map(|s| {
            let v = &s["n_prompt_tokens_processed"];
            v.as_u64()
                .or_else(|| v.as_str()?.trim().parse().ok())
                .or_else(|| v.as_f64().map(|n| n as u64))
        })
        .max()?;
    (best > 0).then(|| json!({"processed":best}))
}
pub fn get_prefill_progress(host: &mut impl RuntimeHost, model: &str) -> Option<Value> {
    prefill_progress(&managed_get_json(host, "/slots", model, 2)?)
}
crate::native::inputs::fields! {
    Msg {
        data || {},
        event => "",
        model => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        progress || {},
        status => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Slot {
        is_processing,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Progress {
        current => "",
        stages || [],
        value,
    }
    Slot {
        n_prompt_tokens_processed || 0,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_percent ["percent"],
        set_stage ["stage"],
        set_ts ["ts"],
        set_value ["value"],
    }
}

crate::native::inputs::checks! {
    Slot {
        has_is_processing ["is_processing"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sse_chunks_and_expiry() {
        let mut s = LoadProgress::default();
        s.feed(b"data: bad\ndata: {\"model\":\"x\",", 1.);
        s.feed(b"\"event\":\"model_status\",\"data\":{\"status\":\"loading\",\"progress\":{\"current\":\"text_model\",\"stages\":[\"text_model\",\"vision\"],\"value\":1}}}\r\n",2.);
        assert_eq!(s.get_loading_progress(121.)["x"]["percent"], 85);
        assert_eq!(s.get_loading_progress(122.), json!({}));
        assert_eq!(composite_percent(&["x"], "x", 0.125), 12);
        assert_eq!(
            prefill_progress(
                &json!([{"is_processing":false,"n_prompt_tokens_processed":300},{"is_processing":true,"n_prompt_tokens_processed":"42"}])
            ),
            Some(json!({"processed":42}))
        );
    }
}
