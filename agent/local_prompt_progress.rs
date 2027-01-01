use serde_json::{json, Value};
pub fn with_prompt_progress(mut request: Value) -> Value {
    if let Some(map) = request.as_object_mut() {
        let body = map.entry("extra_body").or_insert(json!({}));
        if !body.is_object() {
            *body = json!({})
        }
        if let Some(extra) = body.as_object_mut() {
            extra.entry("return_progress").or_insert(true.into());
        }
    }
    request
}
pub fn prompt_progress(chunk: &Value) -> Option<&Value> {
    let progress = chunk["model_extra"]
        .get("prompt_progress")
        .filter(|p| !p.is_null())
        .unwrap_or(&chunk["prompt_progress"]);
    if !progress.is_object() {
        return None;
    }
    for choice in chunk["choices"].as_array().into_iter().flatten() {
        if !choice["finish_reason"].is_null() && choice["finish_reason"] != "" {
            return None;
        }
        for key in [
            "content",
            "tool_calls",
            "reasoning_content",
            "reasoning",
            "refusal",
        ] {
            let item = &choice["delta"][key];
            if !(item.is_null() || item == "" || item.as_array().is_some_and(Vec::is_empty)) {
                return None;
            }
        }
    }
    Some(progress)
}
fn count(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}
pub fn prompt_progress_percent(p: &Value) -> Option<u8> {
    let total = count(&p["total"])?;
    let n = if p["processed"].is_null() {
        0
    } else {
        count(&p["processed"])?
    };
    (total > 0).then(|| {
        (n as f64 / total as f64 * 100.)
            .round_ties_even()
            .clamp(0., 100.) as u8
    })
}
pub struct PromptReadingClock {
    mark: f64,
    processed: i64,
    server_ms: i64,
    pub seconds: f64,
}
impl PromptReadingClock {
    pub fn new(started: f64) -> Self {
        Self {
            mark: started,
            processed: -1,
            server_ms: 0,
            seconds: 0.,
        }
    }
    pub fn tick(&mut self, p: &Value, now: f64) -> Option<f64> {
        if !now.is_finite() {
            return None;
        }
        let wall = now - self.mark;
        self.mark = now;
        let processed = count(&p["processed"])?;
        if processed <= self.processed {
            return None;
        }
        self.processed = processed;
        let server = count(&p["time_ms"]).map_or(wall, |ms| {
            let d = ms.saturating_sub(self.server_ms);
            self.server_ms = ms;
            d as f64 / 1000.
        });
        let spent = server.min(wall).max(0.);
        self.seconds += spent;
        Some(spent)
    }
}

crate::native::inputs::fields! {
    Chunk {
        choices,
        prompt_progress,
    }
    Extra {
        prompt_progress,
    }
    Kwargs {
        extra_body,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Choice {
        delta,
        finish_reason,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Progress {
        processed || 0,
        total || 0,
    }
}

crate::native::inputs::edits! {
    Merged {
        setdefault_return_progress insert ["return_progress"] => true,
    }
}
