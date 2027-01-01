use super::{
    recovery::call_names,
    tool_call_entries::canonical_name,
    turns::{coalesce_tool_call_id, TOOL_CALL_UID, TOOL_CALL_UIDS},
};
use serde_json::Value;
use std::collections::HashSet;

fn claim_ids<'a>(call: &'a Value, taken: &mut HashSet<&'a str>) -> bool {
    let mut own = Vec::new();
    for field in ["id", "call_id", "response_item_id"] {
        if call[field].is_null() {
            continue;
        }
        let Some(id) = call[field].as_str() else {
            return false;
        };
        if id.is_empty() || id.trim() != id || id.contains('|') || taken.contains(id) {
            return false;
        }
        own.push(id);
    }
    taken.extend(own);
    true
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
    }
}

fn same_tool(call: &Value, result: &Value) -> bool {
    let name = if truthy(&result["tool_name"]) {
        &result["tool_name"]
    } else {
        &result["name"]
    };
    if !truthy(name) || call["function"]["name"] == *name {
        return true;
    }
    let Some(name) = name.as_str() else {
        return false;
    };
    let names = call_names(call);
    names.is_empty() || names.iter().any(|n| n == canonical_name(name))
}

/// Return the exclusive end of a complete, unambiguous batch, or zero.
pub fn plain_run_end(messages: &[Value], index: usize) -> usize {
    let Some(row) = messages.get(index) else {
        return 0;
    };
    let Some(calls) = row["tool_calls"].as_array().filter(|a| !a.is_empty()) else {
        return 0;
    };
    let end = index + 1 + calls.len();
    if end > messages.len() || messages.get(end).is_some_and(|m| m["role"] == "tool") {
        return 0;
    }
    if matches_run(row, calls, messages[index + 1..end].iter()) {
        end
    } else {
        0
    }
}

pub(super) fn matches_run<'a>(
    row: &Value,
    calls: &[Value],
    results: impl ExactSizeIterator<Item = &'a Value>,
) -> bool {
    if calls.len() != results.len() {
        return false;
    }
    let mut taken = HashSet::new();
    let uids = &row[TOOL_CALL_UIDS];
    for (call, result) in calls.iter().zip(results) {
        let id = coalesce_tool_call_id(call);
        if id.is_empty()
            || result["role"] != "tool"
            || result["tool_call_id"] != id
            || truthy(&result["_projected_orphan"])
            || !claim_ids(call, &mut taken)
            || !same_tool(call, result)
        {
            return false;
        }
        let uid = &result[TOOL_CALL_UID];
        if truthy(uid)
            && truthy(uids)
            && (!uids.is_object() || uids.get(id).is_some_and(|v| v != uid))
        {
            return false;
        }
    }
    true
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        call_id,
        function,
        id,
    }
    Function {
        name,
    }
    Result {
        name,
        projected_orphan ["_projected_orphan"],
        role,
        tool_call_id,
        tool_name,
    }
    Row {
        tool_calls,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Call {
        call_id_or_id ["call_id", "id"],
    }
    Result {
        tool_name_or_name ["tool_name", "name"],
    }
}

crate::native::inputs::checks! {
    Result {
        role_is_tool ["role"] eq => "tool",
    }
}
