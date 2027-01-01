use serde_json::{json, Value};
pub const REPAIRED: &str = "repaired";
pub const STOPPED: &str = "stopped";
pub const EXHAUSTED: &str = "exhausted";
#[derive(Default)]
pub struct TurnReceipts {
    open: Vec<Value>,
    resolved: Vec<Value>,
}
impl TurnReceipts {
    pub fn note_attempt(
        &mut self,
        cause: &str,
        discarded: Option<(&str, &str)>,
        waited_s: f64,
        strip: impl Fn(&str) -> String,
    ) {
        let i=self.open.iter().position(|v|v["cause"]==cause).unwrap_or_else(||{
self.open.push(json!({"cause":cause,"attempts":0,"discarded_chars":0,"delivered_chars":0,"waited_s":0.0}));
self.open.len()-1
});
        let r = &mut self.open[i];
        r["attempts"] = (r["attempts"].as_u64().unwrap_or(0) + 1).into();
        let wait = if waited_s.is_finite() {
            waited_s.max(0.)
        } else {
            0.
        };
        r["waited_s"] =
            (((r["waited_s"].as_f64().unwrap_or_default() + wait) * 10.).round_ties_even() / 10.)
                .into();
        if let Some((response, streamed)) = discarded {
            let total = strip(response).trim().chars().count();
            let delivered = strip(streamed).trim().chars().count().min(total);
            for (key, n) in [
                ("delivered_chars", delivered),
                ("discarded_chars", total - delivered),
            ] {
                r[key] = (r[key].as_u64().unwrap_or(0) + n as u64).into()
            }
        }
    }
    pub fn resolve(&mut self, cause: &str, resolution: &str) -> Option<&Value> {
        let i = self.open.iter().position(|v| v["cause"] == cause)?;
        let mut r = self.open.remove(i);
        r["resolution"] = resolution.into();
        self.resolved.push(r);
        self.resolved.last()
    }
    pub fn export(&mut self, result: &mut Value) {
        if !result.is_object() {
            return;
        }
        let outcome = if result["interrupted"] == true {
            STOPPED
        } else if result["completed"] == true && result["failed"] != true {
            REPAIRED
        } else {
            EXHAUSTED
        };
        for mut r in self.open.drain(..) {
            r["resolution"] = outcome.into();
            self.resolved.push(r)
        }
        if !self.resolved.is_empty() {
            result["retry_receipts"] = Value::Array(self.resolved.clone());
        }
    }
}
pub fn describe(r: &Value) -> String {
    let cause = match r["cause"].as_str().unwrap_or_default() {
        "invalid_tool_args" => "invalid tool arguments",
        "invalid_tool_name" => "unknown tool name",
        "provider_delay" => "provider retry wait",
        v => v,
    };
    let n = r["attempts"].as_u64().unwrap_or_default();
    let mut parts = vec![format!("{n} attempt{}", if n == 1 { "" } else { "s" })];
    let wait = r["waited_s"].as_f64().unwrap_or_default();
    if wait > 0. {
        parts.push(format!("waited {wait:.1}s"))
    }
    let (d, s) = (&r["discarded_chars"], &r["delivered_chars"]);
    if d != 0 || s != 0 {
        parts.push(format!("{d} chars discarded, {s} already shown"))
    }
    format!(
        "↻ Retry {}: {cause} ({})",
        r["resolution"].as_str().unwrap_or_default(),
        parts.join(", ")
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        completed,
        failed,
        interrupted,
    }
}

crate::native::inputs::required! {
    Receipt {
        attempts,
        cause,
        delivered_chars,
        discarded_chars,
        resolution,
        waited_s,
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_resolution ["resolution"],
        set_waited_s ["waited_s"],
    }
    Result {
        set_retry_receipts ["retry_receipts"],
    }
}
