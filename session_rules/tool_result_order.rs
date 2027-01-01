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
