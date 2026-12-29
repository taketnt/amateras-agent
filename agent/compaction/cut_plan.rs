//! Select a compaction window without splitting a tool response bundle.
use super::row_kinds::{genuine_turn, is_summary_carrier, truthy};
use crate::session_rules::turns::{tool_call_id_variants, tool_result_id_variants};
use serde_json::Value;
use std::{collections::HashSet, ops::Range};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CutWindow {
    pub head_end: usize,
    pub tail_start: usize,
    pub n_messages: usize,
}
impl CutWindow {
    /// Clip signed boundaries supplied by history cursors before slicing.
    pub fn new(head_end: isize, tail_start: isize, n_messages: usize) -> Self {
        Self {
            head_end: head_end.max(0) as usize,
            tail_start: tail_start.max(0) as usize,
            n_messages,
        }
    }

    pub fn middle_range(self) -> Range<usize> {
        let start = self.head_end.min(self.n_messages);
        start..self.tail_start.clamp(start, self.n_messages)
    }
    pub fn middle_count(self) -> usize {
        self.middle_range().len()
    }
    pub fn is_empty(self) -> bool {
        self.middle_range().is_empty()
    }
}

pub fn align_boundary_forward(messages: &[Value], mut idx: usize) -> usize {
    while idx < messages.len() && messages[idx]["role"] == "tool" {
        idx += 1;
    }
    idx
}
pub fn align_boundary_backward(messages: &[Value], idx: usize) -> usize {
    if idx == 0 || idx >= messages.len() {
        return idx;
    }
    messages[..idx]
        .iter()
        .rposition(|m| m["role"] != "tool")
        .filter(|&i| messages[i]["role"] == "assistant" && truthy(&messages[i]["tool_calls"]))
        .unwrap_or(idx)
}

pub fn walk_tail_budget(
    messages: &[Value],
    head_end: usize,
    ceiling: usize,
    min_tail: usize,
    cut_at_break: bool,
    mut price: impl FnMut(usize) -> usize,
) -> (usize, usize) {
    let mut total = 0usize;
    let mut cut = messages.len();
    for i in (head_end..messages.len()).rev() {
        let next = total.saturating_add(price(i));
        if next > ceiling && messages.len() - i >= min_tail {
            return (if cut_at_break { i } else { cut }, total);
        }
        total = next;
        cut = i;
    }
    (cut, total)
}

pub fn is_real_user_turn(message: &Value) -> bool {
    (!truthy(&message["display_kind"]) || message["display_kind"] == "steer")
        && genuine_turn(message, false)
}
pub fn real_user_indices_desc(messages: &[Value], head_end: usize) -> Vec<usize> {
    (head_end..messages.len())
        .rev()
        .filter(|&i| is_real_user_turn(&messages[i]))
        .collect()
}
pub fn find_last_user_idx(messages: &[Value], head_end: usize) -> Option<usize> {
    (head_end..messages.len())
        .rev()
        .find(|&i| is_real_user_turn(&messages[i]))
}
pub fn find_last_assistant_idx(
    messages: &[Value],
    head_end: usize,
    is_summary: Option<fn(&Value) -> bool>,
) -> Option<usize> {
    find_last_assistant_idx_with(messages, head_end, is_summary.unwrap_or(is_summary_carrier))
}

pub fn find_last_assistant_idx_with(
    messages: &[Value],
    head_end: usize,
    mut check: impl FnMut(&Value) -> bool,
) -> Option<usize> {
    let mut last = None;
    for i in (head_end..messages.len()).rev() {
        let msg = &messages[i];
        if msg["role"] != "assistant" || check(msg) {
            continue;
        }
        last.get_or_insert(i);
        let c = &msg["content"];
        if c.as_str().is_some_and(|s| !s.trim().is_empty())
            || c.as_array().is_some_and(|a| {
                a.iter().any(|p| {
                    let v = if truthy(&p["text"]) {
                        &p["text"]
                    } else {
                        &p["content"]
                    };
                    v.as_str().is_some_and(|t| !t.trim().is_empty())
                })
            })
        {
            return Some(i);
        }
    }
    last
}

pub fn sanitize_tool_pairs(mut messages: Vec<Value>, quiet_mode: bool) -> Vec<Value> {
    let mut declared = HashSet::<String>::new();
    let mut returned = HashSet::<String>::new();
    for row in &messages {
        if row["role"] == "assistant" {
            for call in row["tool_calls"].as_array().into_iter().flatten() {
                declared.extend(tool_call_id_variants(call).into_iter().map(str::to_owned));
            }
        } else if row["role"] == "tool" {
            returned.extend(
                tool_result_id_variants(&row["tool_call_id"])
                    .into_iter()
                    .map(str::to_owned),
            );
        }
    }
    let before = messages.len();
    messages.retain(|m| {
        if m["role"] != "tool" {
            return true;
        }
        let ids = tool_result_id_variants(&m["tool_call_id"]);
        ids.is_empty() || ids.iter().any(|id| declared.contains(*id))
    });
    if !quiet_mode && before != messages.len() {
        eprintln!(
            "Compression sanitizer removed {} orphaned tool results",
            before - messages.len()
        );
    }
    let missing = messages
        .iter()
        .filter(|m| m["role"] == "assistant")
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
        .any(|call| {
            let ids = tool_call_id_variants(call);
            !ids.is_empty() && !ids.iter().any(|id| returned.contains(*id))
        });
    if !missing {
        return messages;
    }
    let last = messages.iter().rposition(|m| m["role"] != "tool");
    let mut stripped = 0;
    for (i, row) in messages.iter_mut().enumerate() {
        if Some(i) == last || row["role"] != "assistant" {
            continue;
        }
        let Some(calls) = row.get_mut("tool_calls").and_then(Value::as_array_mut) else {
            continue;
        };
        let n = calls.len();
        calls.retain(|call| {
            tool_call_id_variants(call)
                .iter()
                .any(|id| returned.contains(*id))
        });
        stripped += n - calls.len();
        if n > 0 && calls.is_empty() {
            row.as_object_mut().unwrap().remove("tool_calls");
            if !truthy(&row["content"])
                || row["content"].as_str().is_some_and(|s| s.trim().is_empty())
            {
                row["content"] = "(tool call removed)".into();
            }
        }
    }
    if !quiet_mode && stripped > 0 {
        eprintln!("Compression sanitizer stripped {stripped} orphaned tool calls");
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn boundaries_and_budget_stop_before_pricing_the_rest() {
        let rows = [
            json!({"role":"assistant","tool_calls":[{}]}),
            json!({"role":"tool"}),
            json!({"role":"tool"}),
            json!({"role":"user","content":"ok"}),
        ];
        assert_eq!(align_boundary_forward(&rows, 1), 3);
        assert_eq!(align_boundary_backward(&rows, 2), 0);
        assert_eq!(
            walk_tail_budget(&rows, 0, 5, 1, true, |i| {
                assert!(i >= 2);
                3
            }),
            (2, 3)
        );
        assert_eq!(walk_tail_budget(&rows, 0, 5, 1, false, |_| 3), (3, 3));
        assert!(CutWindow {
            head_end: 5,
            tail_start: 2,
            n_messages: 4
        }
        .is_empty());
    }

    #[test]
    fn preserve_live_call_and_remove_stranded_pairs() {
        let input = vec![
            json!({"role":"assistant","tool_calls":[{"id":"lost"}]}),
            json!({"role":"assistant","tool_calls":[{"id":"a|b"},{"id":"c"}]}),
            json!({"role":"tool","tool_call_id":"b"}),
            json!({"role":"tool","tool_call_id":"ghost"}),
            json!({"role":"assistant","tool_calls":[{"id":"inflight"}]}),
        ];
        let out = sanitize_tool_pairs(input, true);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0]["content"], "(tool call removed)");
        assert_eq!(out[1]["tool_calls"].as_array().unwrap().len(), 1);
        assert_eq!(out[3]["tool_calls"][0]["id"], "inflight");
    }

    #[test]
    fn prefer_readable_assistant_and_exclude_internal_users() {
        let rows = [
            json!({"role":"user","content":"a"}),
            json!({"role":"assistant","content":"ok"}),
            json!({"role":"user","display_kind":"internal_notification","content":"b"}),
            json!({"role":"assistant","tool_calls":[{}]}),
        ];
        assert_eq!(find_last_user_idx(&rows, 0), Some(0));
        assert_eq!(find_last_assistant_idx(&rows, 0, None), Some(1));
        assert_eq!(find_last_assistant_idx(&rows, 2, None), Some(3));
    }

    #[test]
    fn signed_cut_bounds_and_budget_invariants() {
        for count in 0..=25 {
            for head in -5..=30 {
                for tail in -5..=30 {
                    let w = CutWindow::new(head, tail, count);
                    let r = w.middle_range();
                    assert!(r.start <= r.end && r.end <= count);
                    assert_eq!(w.middle_count(), r.len());
                    assert_eq!(w.is_empty(), r.is_empty());
                }
            }
        }
        let prices = [0, 7, 1, 3, 4, 0, 9, 2];
        let rows = vec![Value::Null; prices.len()];
        for head in 0..=rows.len() {
            for ceiling in 0..=30 {
                for minimum in 0..=rows.len() {
                    let walk = |at_break| {
                        walk_tail_budget(&rows, head, ceiling, minimum, at_break, |i| prices[i])
                    };
                    let (keep, sum) = walk(false);
                    let (cut, same) = walk(true);
                    assert_eq!(sum, prices[keep..].iter().sum::<usize>());
                    assert_eq!(sum, same);
                    assert!(cut >= head && (cut == keep || cut + 1 == keep));
                }
            }
        }
    }

    #[test]
    fn anchor_search_honors_metadata_and_merged_human_turns() {
        let runtime = "[IMPORTANT: 2 background processes completed.]";
        let merged = format!("{runtime}\n\nresume");
        let rows = [
            json!({"role":"user","content":runtime}),
            json!({"role":"user","content":merged,"_merged_turn_prefix":runtime}),
            json!({"role":"user","display_kind":"steer","content":"go"}),
            json!({"role":"user","content":"[Mon 2026-02-02 12:00:00 UTC] Cronjob Response: done"}),
            json!({"role":"assistant","content":[{"content":"answer"}]}),
            json!({"role":"assistant","content":"skip"}),
        ];
        assert_eq!(real_user_indices_desc(&rows, 0), vec![2, 1]);
        assert_eq!(find_last_user_idx(&rows, 3), None);
        let skip = "skip".to_owned();
        assert_eq!(
            find_last_assistant_idx_with(&rows, 0, |m| m["content"] == skip),
            Some(4)
        );
        assert!(is_real_user_turn(
            &json!({"role":"user","content":"You've reached the maximum number of iterations?"})
        ));
    }

    #[test]
    fn every_tool_group_boundary_is_idempotent() {
        let mut rows = Vec::new();
        for len in 1..=3 {
            rows.push(json!({"role":"assistant","tool_calls":[{"id":"x"}]}));
            rows.extend((0..len).map(|_| json!({"role":"tool","tool_call_id":"x"})));
            rows.push(json!({"role":"user","content":"next"}));
        }
        for i in 0..=rows.len() {
            let a = align_boundary_forward(&rows, i);
            let b = align_boundary_backward(&rows, i);
            assert!(b <= i && i <= a && a <= rows.len());
            assert_eq!(align_boundary_forward(&rows, a), a);
            assert_eq!(align_boundary_backward(&rows, b), b);
        }
    }
}
