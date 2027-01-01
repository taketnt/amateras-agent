//! Prepare persistent-mode changes locally. Advance state only on explicit acceptance.
use super::{codex_headers::is_official_codex_base_url, codex_service_tiers::Budget};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub const META_PREFIX: &str = "codex.persistent_turn.v1.";
const REPLACE:&str="These persistent-mode instructions replace all previously provided persistent-mode instructions.";
const REMOVE: &str = "The previously provided persistent-mode instructions no longer apply.";
const REMOVE_BUDGET: &str = "The previous reasoning budget and deadline no longer apply.";
pub fn persistent_turn_eligible(provider: &str, mode: &str, base: &str, model: &str) -> bool {
    let name = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    provider == "openai-codex"
        && mode == "codex_responses"
        && is_official_codex_base_url(base)
        && matches!(name.as_str(), "gpt-6.3-astra" | "gpt-6.3-astra-900k")
}
pub fn request_reasoning(
    config: &Value,
    offered: bool,
    side_request: bool,
    ordinary: &Value,
) -> (Value, bool) {
    let persistent = config["enabled"] != false
        && config["effort"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("persistent"));
    if persistent && (!offered || side_request) {
        if ordinary["effort"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("persistent"))
        {
            return (Value::Null, true);
        }
        return (ordinary.clone(), true);
    }
    (config.clone(), false)
}
fn hash(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))[..24].into()
}
pub fn turn_identity(turn_id: &str, items: &[Value]) -> Option<String> {
    if !turn_id.is_empty() {
        return Some(hash(&json!(["turn", turn_id])));
    }
    let users: Vec<_> = items.iter().filter(|m| m["role"] == "user").collect();
    Some(hash(&json!([users.len(), users.last()?])))
}
pub fn format_deadline(epoch: u64) -> Option<String> {
    if epoch > 253402300799 {
        return None;
    }
    let days = epoch / 86400 + 719468;
    let era = days / 146097;
    let rem = days % 146097;
    let y = (rem - rem / 1460 + rem / 36524 - rem / 146096) / 365;
    let day = rem - (365 * y + y / 4 - y / 100);
    let m = (5 * day + 2) / 153;
    let d = day - (153 * m + 2) / 5 + 1;
    let year = era * 400 + y + u64::from(m >= 10);
    let month = if m < 10 { m + 3 } else { m - 9 };
    Some(format!(
        "{year:04}-{month:02}-{d:02} {:02}:{:02}:{:02} UTC",
        epoch / 3600 % 24,
        epoch / 60 % 60,
        epoch % 60
    ))
}
#[derive(Clone, PartialEq)]
pub struct PersistentTurnState {
    data: Value,
}
pub struct Proposal {
    previous: Value,
    next: Value,
    pub notices: Vec<String>,
}
impl PersistentTurnState {
    pub fn new(session: &str) -> Option<Self> {
        (!session.trim().is_empty()).then(|| Self {
            data: json!({"session_id":session,"mode_known":false,"budget_known":false}),
        })
    }
    pub fn snapshot(&self) -> Value {
        self.data.clone()
    }
    pub fn restore(session: &str, data: &Value) -> Option<Self> {
        if session.is_empty()
            || data["session_id"] != session
            || !data["mode_known"].is_boolean()
            || !data["budget_known"].is_boolean()
        {
            return None;
        }
        let mut recovered = Self::new(session)?;
        for k in [
            "mode_known",
            "budget_known",
            "turn_start",
            "renewal",
            "mode_hash",
            "budget_instr_hash",
            "budget_deadline_hash",
            "turn_id",
        ] {
            let v = &data[k];
            if !v.is_null() && !k.ends_with("_known") {
                if matches!(k, "turn_start" | "renewal") {
                    v.as_u64()?;
                } else if !v
                    .as_str()
                    .is_some_and(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return None;
                }
            }
            recovered.data[k] = v.clone()
        }
        Some(recovered)
    }
    pub fn prepare(
        &self,
        turn: &str,
        instructions: &str,
        budget: Option<&Budget>,
        now: u64,
    ) -> Option<Proposal> {
        if turn.is_empty() {
            return None;
        }
        let mut next = self.data.clone();
        let mut notices = Vec::new();
        let current = if instructions.is_empty() {
            Value::Null
        } else {
            json!(hash(&json!(instructions)))
        };
        if next["mode_known"] != true || next["mode_hash"] != current {
            let previous = next["mode_known"] == true && !next["mode_hash"].is_null();
            if !instructions.is_empty() {
                let body = if previous {
                    format!("{REPLACE}\n\n{instructions}")
                } else {
                    instructions.to_owned()
                };
                notices.push(format!("<persistent_mode>\n{body}\n</persistent_mode>"));
            } else if previous {
                notices.push(REMOVE.into())
            }
            next["mode_known"] = json!(true);
            next["mode_hash"] = current;
        }
        let identity = hash(&json!(["turn", turn]));
        if next["turn_id"] != identity.as_str() {
            next["turn_id"] = json!(identity);
            next["turn_start"] = json!(now);
            next["renewal"] = Value::Null;
        }
        if let Some(b) = budget {
            let mut start = next["turn_start"].as_u64().unwrap_or(now);
            if let Some(interval) = b.refresh_interval_seconds {
                start = next["renewal"].as_u64().unwrap_or(start);
                if now.checked_sub(start)? >= interval {
                    start = now;
                    next["renewal"] = json!(now)
                }
            }
            if now < start {
                return None;
            }
            next["turn_start"] = json!(next["turn_start"].as_u64().unwrap_or(now));
            let deadline = format_deadline(start.checked_add(b.budget_seconds)?)?;
            let msg = b.deadline_template.replace("{{ deadline }}", &deadline);
            let ih = hash(&json!([identity, b.instructions]));
            let dh = hash(&json!(msg));
            let same = next["budget_known"] == true && next["budget_instr_hash"] == ih.as_str();
            if !same || next["budget_deadline_hash"] != dh.as_str() {
                let body = if same {
                    format!("{msg} This replaces the previous task deadline.")
                } else {
                    format!("{}\n\n{msg}", b.instructions)
                };
                notices.push(format!(
                    "<developer_instructions>{body}</developer_instructions>"
                ));
                next["budget_known"] = json!(true);
                next["budget_instr_hash"] = json!(ih);
                next["budget_deadline_hash"] = json!(dh);
            }
        } else if !next["budget_instr_hash"].is_null() {
            notices.push(REMOVE_BUDGET.into());
            next["budget_instr_hash"] = Value::Null;
            next["budget_deadline_hash"] = Value::Null
        }
        Some(Proposal {
            previous: self.data.clone(),
            next,
            notices,
        })
    }
    pub fn request_accepted(&mut self, proposal: Proposal) -> bool {
        if proposal.previous != self.data {
            return false;
        }
        self.data = proposal.next;
        true
    }
}

crate::hermes_cli::config::readers! {
    Config {
        enabled,
        effort,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Ledger {
        anchor: i64,
        prefix_hash: String,
        items: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
        span: i64 => 0,
    }
}

pub const ORDERED_CODEX_ONLY_TOOLS: &[&str] = &[
    "update_up_next",
    "send_message_to_user_async",
    "send_user_message_async",
];

crate::native::inputs::fields! {
    ApiKwargs {
        input,
        model,
    }
    Kwargs {
        reasoning,
        tools,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        budget_deadline_hash,
        budget_instr_hash,
        budget_known,
        catalog,
        ledger,
        mode_hash,
        mode_known,
        renewal,
        session_id,
        turn_id,
        turn_start,
    }
    Error {
        message,
    }
    Item {
        role,
    }
    Snapshot {
        reasoning_config,
    }
    Tool {
        function || {},
        name,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        effort || "",
    }
}

crate::native::inputs::required! {
    Budget {
        budget_seconds,
        deadline_template,
        instructions,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Text {
        clock_curr_time ["clock.curr_time"],
    }
    Tools {
        clarify ["clarify"],
        send_message ["send_message"],
        terminal ["terminal"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Budget {
        refresh_interval_seconds,
    }
    Config {
        enabled,
    }
    Reasoning {
        effort,
    }
    Resolved {
        effort || "",
        enabled,
    }
}

crate::native::inputs::assign! {
    ApiKwargs {
        set_input ["input"],
    }
    Data {
        set_catalog ["catalog"],
        set_ledger ["ledger"],
    }
    Snapshot {
        set_reasoning_config ["reasoning_config"],
    }
}

crate::native::inputs::checks! {
    Config {
        enabled_is_not_false ["enabled"] ne => false,
    }
    Data {
        has_budget_known ["budget_known"] truthy,
        has_mode_known ["mode_known"] truthy,
    }
    Reasoning {
        effort_is_disabled ["effort"] eq => "disabled",
    }
    Resolved {
        enabled_is_not_false ["enabled"] ne => false,
    }
    Snapshot {
        reasoning_config_is_not_null ["reasoning_config"] ne => null,
    }
}

crate::native::inputs::normalized! {
    Config {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
    Resolved {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
}
