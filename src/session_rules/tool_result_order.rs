use super::{
    plain_batches::{matches_run, plain_run_end},
    recovery::tool_run_end,
    turns::coalesce_tool_call_id,
};
use serde_json::Value;
use std::collections::HashMap;

/// Restore complete batches with distinct primary ids. Ambiguous runs stay untouched.
/// Returns the number of batches reordered, not the number of individual rows.
pub fn order_tool_results_by_call(messages: &mut [Value]) -> usize {
    let mut repairs = 0;
    let mut i = 0;
    while i < messages.len() {
        let index = i;
        i += 1;
        if messages[index]["role"] != "assistant" {
            continue;
        }
        let Some(calls) = messages[index]["tool_calls"]
            .as_array()
            .filter(|a| a.len() > 1)
        else {
            continue;
        };
        let start = i;
        i = tool_run_end(messages, start);
        if i - start != calls.len() || plain_run_end(messages, index) != 0 {
            continue;
        }
        let mut slots = HashMap::new();
        for (j, call) in calls.iter().enumerate() {
            slots.insert(coalesce_tool_call_id(call), j);
        }
        if slots.len() != calls.len() {
            continue;
        }
        let mut indices = vec![0; calls.len()];
        for (offset, result) in messages[start..i].iter().enumerate() {
            if let Some(slot) = result["tool_call_id"]
                .as_str()
                .and_then(|id| slots.remove(id))
            {
                indices[slot] = start + offset;
            }
        }
        if !slots.is_empty() {
            continue;
        }
        // Prove name, uid and alias consistency before mutating the history.
        if !matches_run(
            &messages[index],
            calls,
            indices.iter().map(|&j| &messages[j]),
        ) {
            continue;
        }
        // Each index occurs exactly once. Move potentially large tool payloads.
        let reordered: Vec<Value> = indices.into_iter().map(|j| messages[j].take()).collect();
        for (dst, src) in messages[start..i].iter_mut().zip(reordered) {
            *dst = src;
        }
        repairs += 1;
    }
    repairs
}
