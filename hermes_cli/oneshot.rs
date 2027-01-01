//! Local one-shot result accounting. No provider or billing requests.
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{io, path::Path};

const COUNTERS: &[&str] = &[
    "api_calls",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
];

pub fn oneshot_exit_code(response: Option<&str>, result: &Value) -> i32 {
    if result["interrupted"] == true {
        130
    } else if result["failed"] == true || result["partial"] == true || result["completed"] == false
    {
        2
    } else if response.unwrap_or_default().trim().is_empty() {
        1
    } else {
        0
    }
}

pub fn normalize_toolsets(input: &Value) -> Option<Vec<String>> {
    let items = input
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(std::slice::from_ref(input));
    let names: Vec<_> = items
        .iter()
        .filter_map(Value::as_str)
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    (!names.is_empty()).then_some(names)
}

fn count(row: &Value, key: &str) -> i64 {
    row[key].as_i64().unwrap_or_default()
}

pub fn auxiliary_delta(before: &Value, after: &Value) -> Value {
    let mut by_task = json!({});
    for (task, row) in after.as_object().into_iter().flatten() {
        let mut delta = json!({});
        let mut changed = false;
        for &key in COUNTERS {
            let n = count(row, key).saturating_sub(count(&before[task], key));
            changed |= n != 0;
            delta[key] = json!(n);
        }
        if changed {
            by_task[task] = delta;
        }
    }
    by_task
}

pub fn usage_report(result: &Value, failure: Option<&str>) -> Value {
    let mut report = json!({"failed": result["failed"] == true || failure.is_some()});
    for &key in COUNTERS.iter().chain(
        [
            "total_tokens",
            "model",
            "provider",
            "session_id",
            "completed",
            "partial",
            "interrupted",
            "turn_exit_reason",
            "service_tier",
        ]
        .iter(),
    ) {
        report[key] = result[key].clone();
    }
    if let Some(error) = failure {
        report["failure"] = json!(error);
    }
    if let Some(tasks) = result["auxiliary_usage"].as_object() {
        let mut totals = json!({"by_task":tasks});
        for &key in COUNTERS {
            totals[key] = json!(tasks
                .values()
                .fold(0_i64, |n, t| n.saturating_add(count(t, key))));
        }
        totals["total_tokens"] =
            json!(count(&totals, "input_tokens").saturating_add(count(&totals, "output_tokens")));
        for key in ["api_calls", "total_tokens"] {
            let n = count(&totals, key).saturating_add(count(&report, key));
            report["total_including_auxiliary"][key] = json!(n);
        }
        report["auxiliary"] = totals;
    }
    report
}

pub fn write_usage_file(path: &Path, result: &Value, failure: Option<&str>) -> io::Result<()> {
    let options = WriteOptions {
        mode: Some(0o600),
        ..Default::default()
    };
    atomic_json_write_with(path, &usage_report(result, failure), &options, false, true)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        auxiliary_usage,
        completed,
        failed,
        interrupted,
        partial,
        service_tier,
        session_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Report {
        api_calls || 0,
        estimated_cost_usd,
    }
}

crate::native::inputs::required! {
    Result {
        auxiliary_usage,
    }
    Totals {
        input_tokens,
        output_tokens,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        failed_or_partial_or_completed ["failed", "partial", "completed"],
    }
}

crate::native::inputs::assign! {
    Report {
        set_auxiliary ["auxiliary"],
        set_failed ["failed"],
        set_failure ["failure"],
        set_service_tier ["service_tier"],
        set_total_including_auxiliary ["total_including_auxiliary"],
    }
    Result {
        set_auxiliary_usage ["auxiliary_usage"],
    }
    Totals {
        set_total_tokens ["total_tokens"],
    }
}

crate::native::inputs::checks! {
    Result {
        completed_is_false ["completed"] eq => false,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        has_partial ["partial"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_and_toolsets() {
        assert_eq!(
            oneshot_exit_code(None, &json!({"failed":true,"interrupted":true})),
            130
        );
        assert_eq!(oneshot_exit_code(Some("ok"), &json!({"partial":true})), 2);
        assert_eq!(oneshot_exit_code(Some(" "), &json!({})), 1);
        assert_eq!(
            normalize_toolsets(&json!(["a, b", " ,c"])).unwrap(),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn only_count_changes() {
        let delta = auxiliary_delta(
            &json!({"a":{"input_tokens":2}}),
            &json!({"a":{"input_tokens":4},"b":{}}),
        );
        let report = usage_report(
            &json!({"auxiliary_usage":delta,"total_tokens":10,"reply":"hidden"}),
            None,
        );
        assert_eq!(report["total_including_auxiliary"]["total_tokens"], 12);
        assert!(report.get("reply").is_none());
        assert!(report["auxiliary"]["by_task"].get("b").is_none());
    }
}
