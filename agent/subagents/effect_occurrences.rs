//! Match a result to one occurrence, including repeated provider call IDs.
use crate::session_rules::{
    tool_outcomes::is_unfinished_tool_result,
    turns::{
        coalesce_tool_call_id, tool_call_id_variants, tool_result_id_variants, TOOL_CALL_UID,
        TOOL_CALL_UIDS,
    },
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Unknown,
    Done,
}
struct Occurrence<'a> {
    call: &'a Value,
    uid: Option<&'a str>,
    base: String,
    index: usize,
    state: State,
}
pub fn pending_calls(history: &[Value]) -> Vec<(&Value, String)> {
    let mut all: Vec<Occurrence<'_>> = vec![];
    let mut since_user = 0;
    let mut reserved: HashMap<usize, HashSet<&str>> = HashMap::new();
    for (index, row) in history.iter().enumerate() {
        match row["role"].as_str() {
            Some("user") => since_user = all.len(),
            Some("assistant") => {
                let msg = row["message_uid"].as_str().filter(|s| !s.is_empty());
                let mut seen = HashMap::new();
                for (n, call) in row["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c.is_object())
                    .enumerate()
                {
                    let id = coalesce_tool_call_id(call);
                    let counter = seen.entry(id).or_insert(0usize);
                    let slot = &row[TOOL_CALL_UIDS][id];
                    let slot = if slot.is_array() {
                        &slot[*counter]
                    } else {
                        slot
                    };
                    *counter += 1;
                    let uid = slot.as_str().filter(|s| !s.is_empty() && !id.is_empty());
                    let base = if let Some(uid) = uid {
                        reserved.entry(index).or_default().insert(uid);
                        uid.into()
                    } else if id.is_empty() {
                        format!(
                            "anon:{}:{n}",
                            msg.map(str::to_owned)
                                .unwrap_or_else(|| format!("@{index}"))
                        )
                    } else if let Some(m) = msg {
                        format!("{m}:{id}")
                    } else {
                        id.into()
                    };
                    all.push(Occurrence {
                        call,
                        uid,
                        base,
                        index,
                        state: State::Open,
                    });
                }
            }
            Some("tool") => {
                let uid = row[TOOL_CALL_UID].as_str().filter(|s| !s.is_empty());
                let ids = tool_result_id_variants(&row["tool_call_id"]);
                let matches = |o: &Occurrence<'_>| !tool_call_id_variants(o.call).is_disjoint(&ids);
                let owner = all[since_user..]
                    .iter()
                    .rev()
                    .find(|o| matches(o))
                    .map(|o| o.index);
                let mut pick = None;
                for state in [State::Open, State::Unknown] {
                    pick = all.iter().position(|o| {
                        o.state == state
                            && if uid.is_some() {
                                o.uid == uid
                            } else {
                                Some(o.index) == owner && matches(o)
                            }
                    });
                    if pick.is_some() {
                        break;
                    }
                }
                if let Some(i) = pick {
                    all[i].state = if is_unfinished_tool_result(row)
                        || row.get("content").is_none_or(Value::is_null)
                    {
                        State::Unknown
                    } else {
                        State::Done
                    };
                }
            }
            _ => {}
        }
    }
    let mut repeats = HashMap::new();
    let mut used = HashSet::new();
    let mut pending = vec![];
    for o in all {
        let count = repeats.entry(o.base.clone()).or_insert(0usize);
        let name = loop {
            *count += 1;
            let candidate = if *count == 1 {
                o.base.clone()
            } else {
                format!("{}#{}", o.base, *count)
            };
            if o.uid != Some(candidate.as_str())
                && reserved
                    .get(&o.index)
                    .is_some_and(|r| r.contains(candidate.as_str()))
            {
                continue;
            }
            if used.insert(candidate.clone()) {
                break candidate;
            }
        };
        if o.state != State::Done {
            pending.push((o.call, name))
        }
    }
    pending
}

crate::native::inputs::fields! {
    Msg {
        role,
        tool_call_id,
        tool_calls,
    }
}
