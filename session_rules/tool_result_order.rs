use super::{
    recovery::{tool_run_end, Batch},
    turns::coalesce_tool_call_id,
};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashSet;

/// Return the source positions in replay order only when a repair is necessary.
fn permutation(assistant: &Value, calls: &[Value], run: &[Value]) -> Option<Vec<usize>> {
    if run.len() < 2 || run.len() > calls.len() {
        return None;
    }
    let mut distinct = HashSet::new();
    if calls.iter().zip(run).all(|(call, result)| {
        let id = coalesce_tool_call_id(call);
        distinct.insert(id) && result["tool_call_id"] == id
    }) {
        return None;
    }

    let batch = Batch::new(assistant, calls);
    let mut slots = vec![None; calls.len()];
    for (position, result) in run.iter().enumerate() {
        let slot = batch.unique_slot(result)?;
        if slots[slot].replace(position).is_some() {
            return None;
        }
    }
    // Missing results leave holes. Never synthesize a result or discard a call.
    let order: Vec<_> = slots.into_iter().flatten().collect();
    (!order.is_sorted()).then_some(order)
}

fn repairs(messages: &[Value]) -> Vec<(usize, Vec<usize>)> {
    let mut plans = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let assistant = &messages[i];
        i += 1;
        if assistant["role"] != "assistant" {
            continue;
        }
        let Some(calls) = assistant["tool_calls"].as_array().filter(|a| a.len() > 1) else {
            continue;
        };
        let start = i;
        i = tool_run_end(messages, start);
        if let Some(order) = permutation(assistant, calls, &messages[start..i]) {
            plans.push((start, order));
        }
    }
    plans
}

fn apply(messages: &mut [Value], plans: Vec<(usize, Vec<usize>)>) {
    for (start, order) in plans {
        let run = &mut messages[start..start + order.len()];
        let ordered: Vec<_> = order.into_iter().map(|i| run[i].take()).collect();
        for (dst, src) in run.iter_mut().zip(ordered) {
            *dst = src;
        }
    }
}

/// Returns the number of reordered batches. Ambiguous runs stay untouched.
pub fn order_tool_results_by_call(messages: &mut [Value]) -> usize {
    let plans = repairs(messages);
    let count = plans.len();
    apply(messages, plans);
    count
}

/// Model input only. Recovery checks must always see the original persisted rows.
pub(crate) fn replay(messages: &[Value]) -> Cow<'_, [Value]> {
    let plans = repairs(messages);
    if plans.is_empty() {
        return Cow::Borrowed(messages);
    }
    let mut copy = messages.to_vec();
    apply(&mut copy, plans);
    Cow::Owned(copy)
}

crate::native::inputs::fields! {
    Msg {
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        tool_call_id,
    }
}

pub(super) fn repair_runs(rows: Vec<(Value, bool)>, store_read: bool) -> Vec<Value> {
    use super::turns::{
        interim, ordered_tool_call_uids, pack_tool_call_uids, set_batch, TOOL_CALL_UIDS,
    };
    let mut iter = rows.into_iter().peekable();
    let mut out = Vec::new();
    while let Some((mut row, durable)) = iter.next() {
        if row["role"] == "tool" {
            continue;
        }
        if row["role"] != "assistant" {
            out.push(row);
            continue;
        }
        let Some(calls) = row["tool_calls"].as_array().filter(|a| !a.is_empty()) else {
            out.push(row);
            continue;
        };
        let mut results = Vec::new();
        while let Some((receipt, _)) = iter.next_if(|(v, _)| v["role"] == "tool") {
            results.push(receipt)
        }
        if super::plain_batches::matches_run(&row, calls, results.iter()) {
            out.push(row);
            out.extend(results);
            continue;
        }
        let batch = Batch::new(&row, calls);
        let partial = durable
            && (store_read
                || results
                    .iter()
                    .any(|r| r["_db_persisted"] == true && batch.unique_slot(r).is_some()));
        let ordered = batch.replay_results(results, partial);
        if !interim(&row) && ordered.iter().any(Option::is_none) {
            let ids = ordered_tool_call_uids(calls, &row[TOOL_CALL_UIDS]);
            let mut kept = Vec::new();
            let mut uids = Vec::new();
            for (index, receipt) in ordered.iter().enumerate() {
                if receipt.is_some() {
                    kept.push(calls[index].clone());
                    uids.push(ids[index]);
                }
            }
            let packed = pack_tool_call_uids(&kept, &uids);
            set_batch(&mut row, kept, packed);
            if !crate::agent::agent_runtime_helpers::has_payload(&row) {
                continue;
            }
        }
        out.push(row);
        out.extend(ordered.into_iter().flatten());
    }
    out
}

crate::native::inputs::required! {
    Msg {
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Assistant {
        tool_calls,
    }
}

crate::native::inputs::edits! {
    Msg {
        pop_tool_calls remove ["tool_calls"] => null,
    }
}

crate::native::inputs::assign! {
    Msg {
        set_tool_calls ["tool_calls"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
    }
}
