use serde_json::Value;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pending,
    Delivered,
    Undelivered,
}
fn silence(s: &str) -> bool {
    let s = s
        .trim()
        .trim_matches(|c: char| {
            c.is_whitespace() || ".,?!;:。！？、*'\"".contains(c) || c == '\u{60}'
        })
        .replace('【', "[")
        .replace('】', "]")
        .to_ascii_uppercase();
    matches!(
        s.as_str(),
        "[SILENT]"
            | "SILENT"
            | "NO_REPLY"
            | "NO REPLY"
            | "[静默]"
            | "静默"
            | "[沉默]"
            | "沉默"
            | "[审核]"
            | "审核"
    )
}
pub fn cron_reply_is_undelivered(reply: &Value, explainer: impl Fn(&str) -> bool) -> bool {
    let text = match reply {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    let text = text.replace(['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}'], "");
    let text = text.trim();
    let first = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let last = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let start = first.trim_start_matches('\u{60}').to_ascii_uppercase();
    text.is_empty()
        || text == "(No response generated)"
        || silence(text)
        || silence(first)
        || silence(last)
        || ["[SILENT]", "[静默]", "[沉默]", "[审核]"]
            .iter()
            .any(|s| start.starts_with(*s))
        || explainer(text)
}
pub struct CronRunRetention {
    active: bool,
    outcome: Outcome,
}
impl CronRunRetention {
    pub fn new(context: &str) -> Self {
        Self {
            active: context == "cron",
            outcome: Outcome::Pending,
        }
    }
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }
    pub fn admit_turn(&mut self, reply: &Value, explainer: impl Fn(&str) -> bool) -> bool {
        if !self.active {
            return true;
        }
        self.outcome = if cron_reply_is_undelivered(reply, explainer) {
            Outcome::Undelivered
        } else {
            Outcome::Delivered
        };
        self.admits_followups()
    }
    pub fn admits_followups(&self) -> bool {
        self.outcome != Outcome::Undelivered
    }
    pub fn admits_session_end(&self, messages: &[Value], explainer: impl Fn(&str) -> bool) -> bool {
        if !self.active || self.outcome != Outcome::Pending {
            return self.admits_followups();
        }
        let Some(row) = messages.iter().rev().find(|m| m["role"] == "assistant") else {
            return true;
        };
        row["tool_calls"].as_array().is_some_and(|v| !v.is_empty())
            || !cron_reply_is_undelivered(&row["content"], explainer)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text => "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Final {
        content,
        tool_calls,
    }
}
