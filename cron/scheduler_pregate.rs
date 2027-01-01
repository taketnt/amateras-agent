//! Forward pre-agent monitor and script results only for the exact claim
//! and input set for which the firer collected them.
use super::{
    scheduler_authority::{journal_path, read_record},
    scheduler_prompt::parse_wake_gate,
};
use serde_json::{json, Value};
use std::path::Path;

pub fn gate_inputs(job: &Value) -> Value {
    json!({
        "monitor":{"monitor_script":job["monitor_script"],"monitor_url":job["monitor_url"],
            "interpreter":job["interpreter"],"workdir":job["workdir"]},
        "script":{"script":job["script"],"interpreter":job["interpreter"],"workdir":job["workdir"]}
    })
}

fn optional_text(v: &Value) -> bool {
    v.is_null() || v.is_string()
}
pub fn valid_prepared(raw: &Value) -> Option<Value> {
    if !raw.is_object()
        || !optional_text(&raw["claim_by"])
        || !optional_text(&raw["monitor_context"])
    {
        return None;
    }
    let state = &raw["monitor_state"];
    if !state.is_null()
        && (!state["hash"].is_string()
            || !state["output"].is_string()
            || !optional_text(&state["baseline"]))
    {
        return None;
    }
    let script = &raw["prerun_script"];
    if !script.is_null()
        && !script
            .as_array()
            .is_some_and(|v| v.len() == 2 && v[0].is_boolean() && v[1].is_string())
    {
        return None;
    }
    Some(
        json!({"monitor_context":raw["monitor_context"],"monitor_state":state,
        "claim_by":raw["claim_by"],"prerun_script":script}),
    )
}

pub fn prepared_from_record(
    record: &Value,
    job: &Value,
    execution_id: &str,
    extra: Option<&str>,
) -> Option<Value> {
    if record["params"]
        != json!({"job_id":job["id"],"request_id":execution_id,"extra_prompt":extra})
    {
        return None;
    }
    let mut prepared = valid_prepared(&record["prepared"])?;
    let inputs = &record["prepared"]["gate_inputs"];
    let current = gate_inputs(job);
    prepared["monitor_ok"] = json!(inputs["monitor"] == current["monitor"]);
    if inputs["script"] != current["script"] {
        prepared["prerun_script"] = Value::Null;
    }
    Some(prepared)
}

pub fn owner_prepared(
    home: &Path,
    job: &Value,
    execution_id: &str,
    extra: Option<&str>,
) -> Option<Value> {
    let path = journal_path(home, job["id"].as_str()?, execution_id);
    prepared_from_record(&read_record(&path).ok()?, job, execution_id, extra)
}

#[derive(Debug, PartialEq)]
pub enum GateResult {
    Ready(Value),
    Silent,
    Early(Value),
}
pub trait Gates {
    fn check_config_and_payload(&mut self, job: &Value) -> Result<(), String>;
    fn monitor(&mut self, job: &Value) -> Result<GateResult, String>;
    fn commit(
        &mut self,
        job: &Value,
        state: &Value,
        claim_by: Option<&str>,
    ) -> Result<bool, String>;
    fn script(&mut self, job: &Value) -> Result<(bool, String), String>;
}

pub fn run_pre_agent_gates(
    job: &Value,
    prepared: Option<&Value>,
    gates: &mut dyn Gates,
) -> Result<GateResult, String> {
    gates.check_config_and_payload(job)?;
    let mut record = match prepared {
        Some(p) => valid_prepared(p).ok_or("invalid gate data")?,
        None => json!({"claim_by":job["fire_claim"]["by"]}),
    };
    if !prepared.is_some_and(|p| p["monitor_ok"] == true) {
        match gates.monitor(job)? {
            GateResult::Ready(v) => {
                record["monitor_context"] = v["monitor_context"].clone();
                record["monitor_state"] = v["monitor_state"].clone();
            }
            early => return Ok(early),
        }
    }
    if prepared.is_some()
        && !record["monitor_state"].is_null()
        && !gates.commit(job, &record["monitor_state"], record["claim_by"].as_str())?
    {
        return Ok(GateResult::Silent);
    }
    if job["script"].as_str().is_some_and(|s| !s.is_empty()) {
        if record["prerun_script"].is_null() {
            record["prerun_script"] = json!(gates.script(job)?);
        }
        let script = &record["prerun_script"];
        if script[0] == true
            && script[1]
                .as_str()
                .is_some_and(|out| out.is_empty() || !parse_wake_gate(out))
        {
            if prepared.is_none() && !record["monitor_state"].is_null() {
                gates.commit(job, &record["monitor_state"], record["claim_by"].as_str())?;
            }
            return Ok(GateResult::Silent);
        }
    }
    record["gate_inputs"] = gate_inputs(job);
    Ok(GateResult::Ready(record))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        execution_id,
        fire_claim,
        name,
        prompt,
    }
    Record {
        params,
        prepared,
    }
    State {
        baseline,
        hash,
        output,
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
    Now {
        monitor,
        script,
    }
    Prepared {
        claim_by,
        monitor_context,
        monitor_ok,
        monitor_state,
        prerun_script,
    }
    Record {
        prepared,
    }
    Row {
        error,
        status,
    }
    State {
        baseline,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        name_or_prompt ["name", "prompt"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        by,
    }
    Inputs {
        monitor,
        script,
    }
    Prepared {
        claim_by,
        monitor_context,
        monitor_state,
        prerun_script,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_booked ["booked"],
        set_pregate ["pregate"],
    }
    Prepared {
        set_monitor_ok ["monitor_ok"],
        set_prerun_script ["prerun_script"] => null,
    }
}

crate::native::inputs::checks! {
    State {
        baseline_is_null ["baseline"] eq => null,
    }
}

crate::native::inputs::normalized! {
    Job {
        script_strip ["script"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_script_is_not_reused() {
        let mut j = json!({"id":"a","script":"first"});
        let r = json!({"params":{"job_id":"a","request_id":"x","extra_prompt":null},
            "prepared":{"gate_inputs":gate_inputs(&j),"prerun_script":[true,"ready"]}});
        assert!(prepared_from_record(&r, &j, "x", Some("other")).is_none());
        j["script"] = json!("second");
        let p = prepared_from_record(&r, &j, "x", None).unwrap();
        assert_eq!(p["monitor_ok"], true);
        assert!(p["prerun_script"].is_null());
    }
}
