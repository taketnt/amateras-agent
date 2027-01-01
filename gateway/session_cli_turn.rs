//! Admission-bound CLI fields. A model override selects a local route plan only.
use super::session_controls::{denied, fields, invalid, ControlResult};
use serde_json::{json, Value};
pub const API_TEXT_LIMIT: usize = 1_000_000;
const SUBMIT: [&str; 6] = [
    "turn_author",
    "api_text",
    "goal_resume",
    "model_override",
    "clarify_batch",
    "observe_computer",
];
pub fn submit_cli_turn_fields(params: &Value) -> Value {
    let mut out = json!({});
    for k in SUBMIT {
        if let Some(v) = params.get(k) {
            out[k] = v.clone();
        }
    }
    out
}
fn clean(v: &Value) -> Option<String> {
    let s:String=v.as_str()?.chars().filter(|c|!c.is_control()&&!matches!(*c,'\u{e000}'..='\u{f8ff}'|'\u{f0000}'..='\u{ffffd}'|'\u{100000}'..='\u{10fffd}')).collect();
    (!s.trim().is_empty()).then(|| s.trim().chars().take(200).collect())
}
fn author(raw: &Value) -> ControlResult {
    let decoded;
    let v = if let Some(text) = raw.as_str() {
        decoded = serde_json::from_str::<Value>(text).map_err(|_| invalid())?;
        &decoded
    } else {
        raw
    };
    let mut id = clean(&v["id"]);
    let name = clean(&v["name"]);
    if id.is_none() && name.is_none() {
        return Err(invalid());
    }
    if let (Some(origin), Some(bot)) = (
        clean(&v["origin"]),
        id.as_deref()
            .and_then(|s| s.strip_prefix("bot:"))
            .filter(|s| !s.contains('/')),
    ) {
        id = Some(format!("bot:{origin}/{bot}").chars().take(200).collect());
    }
    let flag = &v["is_bot"];
    let is_bot = flag == true
        || flag.as_i64().is_some_and(|n| n != 0)
        || flag.as_str().is_some_and(|s| {
            matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        });
    let mut out = json!({"id":id,"name":name,"is_bot":is_bot});
    if let Some(n) = v["hops"].as_u64().filter(|n| (1..=1000).contains(n)) {
        out["hops"] = json!(n);
    }
    Ok(out)
}
fn reasoning(v: &Value) -> Option<Value> {
    let s = v.as_str()?.trim().to_ascii_lowercase();
    match s.as_str() {
        "none" | "false" | "disabled" => Some(json!({"enabled":false})),
        "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent" => {
            Some(json!({"enabled":true,"effort":s}))
        }
        _ => None,
    }
}
fn model_override(v: &Value) -> ControlResult {
    fields(v, &["model", "provider", "reasoning"])?;
    let model = v["model"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let mut out = json!({"model":model});
    if let Some(provider) = v.get("provider") {
        let name = provider.as_str().ok_or_else(invalid)?;
        if !name.is_empty() {
            out["provider"] = json!(name);
        }
    }
    if let Some(level) = v.get("reasoning") {
        reasoning(level).ok_or_else(invalid)?;
        out["reasoning"] = level.clone();
    }
    Ok(out)
}
pub fn admit_cli_turn(p: &Value) -> ControlResult {
    if !p.is_object() {
        return Err(invalid());
    }
    let mut out = json!({});
    if !p["turn_author"].is_null() {
        out["turn_author"] = author(&p["turn_author"])?;
    }
    if !p["goal_resume"].is_null() {
        let token = p["goal_resume"]
            .as_str()
            .filter(|s| (1..=128).contains(&s.chars().count()))
            .ok_or_else(invalid)?;
        out["goal_resume"] = json!(token);
    }
    if !p["api_text"].is_null() {
        let text = p["api_text"]
            .as_str()
            .filter(|s| s.chars().count() <= API_TEXT_LIMIT)
            .ok_or_else(invalid)?;
        if !text.is_empty() {
            out["api_text"] = json!(text);
        }
    }
    if !p["model_override"].is_null() {
        out["model_override"] = model_override(&p["model_override"])?;
    }
    for k in ["clarify_batch", "observe_computer"] {
        if !p[k].is_null()
            && p[k].as_bool().ok_or_else(invalid)?
            && !(k == "observe_computer" && p["finite"] == true)
        {
            out[k] = json!(true);
        }
    }
    if out == json!({}) {
        Ok(out)
    } else {
        Ok(json!({"cli_turn_v1":out}))
    }
}
pub struct CliTurn {
    admission_id: String,
    committed: Value,
}
impl CliTurn {
    pub fn bind(id: &str, fields: &Value) -> ControlResult<Self> {
        let checked = admit_cli_turn(fields)?;
        if id.is_empty() || (*fields != json!({}) && checked["cli_turn_v1"] != *fields) {
            return Err(invalid());
        }
        Ok(Self {
            admission_id: id.to_owned(),
            committed: fields.clone(),
        })
    }
    pub fn cli_turn(&self, id: &str) -> Option<&Value> {
        (self.admission_id == id).then_some(&self.committed)
    }
    pub fn rebind_api_text(&mut self, id: &str, text: &str) -> bool {
        if self.admission_id != id || text.chars().count() > API_TEXT_LIMIT {
            return false;
        }
        self.committed["api_text"] = json!(text);
        true
    }
    pub fn rebind_model_override(&mut self, id: &str, v: &Value) -> ControlResult<bool> {
        if self.admission_id != id {
            return Ok(false);
        }
        self.committed["model_override"] = model_override(v)?;
        Ok(true)
    }
    pub fn one_turn_reasoning(&self, id: &str, configured: &Value) -> Value {
        self.cli_turn(id)
            .and_then(|v| reasoning(&v["model_override"]["reasoning"]))
            .unwrap_or_else(|| configured.clone())
    }
    pub fn turn_selects_route(&self, id: &str, api_settings: &Value) -> bool {
        self.cli_turn(id)
            .is_some_and(|v| v["model_override"].is_object())
            || ["requested_model", "requested_provider", "route"]
                .iter()
                .any(|&k| {
                    api_settings[k].as_str().is_some_and(|s| !s.is_empty())
                        || api_settings[k].as_object().is_some_and(|o| !o.is_empty())
                })
    }
    pub fn one_turn_route(
        &self,
        id: &str,
        allowed: impl FnOnce(&str, Option<&str>) -> bool,
    ) -> ControlResult<Option<Value>> {
        let Some(v) = self.cli_turn(id).and_then(|p| p.get("model_override")) else {
            return Ok(None);
        };
        if !allowed(
            v["model"].as_str().ok_or_else(invalid)?,
            v["provider"].as_str(),
        ) {
            return Err(denied());
        }
        Ok(Some(v.clone()))
    }
    pub fn clarify_batch_turn(&self, id: &str, local_viewer: bool) -> bool {
        local_viewer
            && self
                .cli_turn(id)
                .is_some_and(|v| v["clarify_batch"] == true)
    }
    /// Eligibility only. A tool invocation needs separate authorization.
    pub fn computer_prelude_eligible(
        &self,
        id: &str,
        history_empty: bool,
        finite: Option<bool>,
        source: &str,
        toolsets: &Value,
        tools: &[Value],
    ) -> bool {
        if !history_empty
            || finite != Some(false)
            || source != "cli"
            || *toolsets != json!(["computer_use"])
            || !self
                .cli_turn(id)
                .is_some_and(|v| v["observe_computer"] == true)
        {
            return false;
        }
        let Some(tool) = tools
            .iter()
            .find(|t| t["function"]["name"] == "computer_use")
        else {
            return false;
        };
        let props = &tool["function"]["parameters"]["properties"];
        props.get("device").is_none()
            && props["action"]["enum"]
                .as_array()
                .is_some_and(|a| a.iter().any(|s| s == "program"))
    }
}
pub fn take_cli_result_fields(result: &mut Value) -> Value {
    let mut out = json!({});
    let Some(m) = result.as_object_mut() else {
        return out;
    };
    for k in [
        "pre_transform_response",
        "last_reasoning",
        "response_previewed",
        "response_transformed",
        "turn_exit_reason",
    ] {
        if let Some(v) = m.get(k) {
            out[k] = v.clone();
        }
    }
    out["final_response"] = json!(m
        .get("final_response")
        .and_then(Value::as_str)
        .unwrap_or(""));
    out["pending_steer"] = m.remove("pending_steer").unwrap_or(Value::Null);
    out
}

crate::native::inputs::fields! {
    Params {
        clarify_batch,
        finite,
        goal_resume,
        model_override,
        observe_computer,
    }
    RuntimeKwargs {
        base_url || "",
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        final_response || "",
        session_id,
    }
    Tool {
        function,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Override {
        model,
    }
    Params {
        api_text,
    }
    Props {
        action => {},
    }
    Runtime {
        api_mode || null,
        base_url,
    }
    Schema {
        parameters => {},
    }
}

crate::native::inputs::required! {
    Override {
        model,
        provider,
        reasoning,
    }
    Runtime {
        base_url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Override {
        reasoning ["reasoning"],
    }
    Props {
        device ["device"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Api {
        requested_provider_or_route ["requested_provider", "route"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Api {
        requested_model,
        requested_provider,
        route,
    }
    Fn {
        name,
    }
    Holder {
        auxiliary_usage || {},
    }
}

crate::native::inputs::edits! {
    Result {
        pop_pending_steer remove ["pending_steer"] => null,
    }
}

crate::native::inputs::assign! {
    Committed {
        set_api_text ["api_text"],
        set_clarify_batch ["clarify_batch"] => true,
        set_goal_resume ["goal_resume"],
        set_model_override ["model_override"],
        set_observe_computer ["observe_computer"] => true,
    }
    Fields {
        set_auxiliary_usage ["auxiliary_usage"],
        set_final_response ["final_response"],
        set_pending_steer ["pending_steer"],
    }
    Runtime {
        set_api_mode ["api_mode"],
        set_base_url ["base_url"],
    }
}

crate::native::inputs::checks! {
    Api {
        has_requested_provider ["requested_provider"] truthy,
        has_route ["route"] truthy,
    }
    Fn {
        name_is_computer_use ["name"] eq => "computer_use",
    }
    Runtime {
        has_base_url ["base_url"] truthy,
    }
}
