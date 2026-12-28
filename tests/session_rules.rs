use amateras_agent::session_rules::{
    plain_batches::plain_run_end, tool_call_entries::normalize_tool_call_entries,
    tool_result_order::order_tool_results_by_call, turns::coalesce_tool_call_id,
};
use serde_json::{json, Value};

fn batch() -> Vec<Value> {
    vec![
        json!({"role":"assistant","_tool_call_uids":{"a":"uid-a","b":"uid-b"},"tool_calls":[
            {"id":"item-a","call_id":"a","function":{"name":"todo_list"}},
            {"id":"b","function":{"name":"read"}}]}),
        json!({"role":"tool","tool_call_id":"b","name":"read","content":"second"}),
        json!({"role":"tool","tool_call_id":"a","tool_name":"todo","_tool_call_uid":"uid-a","content":"first"}),
    ]
}

#[test]
fn identity() {
    for (call, expected) in [
        (json!({"id":"fallback","call_id":"  x |item "}), "x"),
        (json!({"id":" x ","call_id":null}), "x"),
        (json!({"id":"x","call_id":" "}), "x"),
        (json!({"id":12}), ""),
    ] {
        assert_eq!(coalesce_tool_call_id(&call), expected);
    }
}

#[test]
fn repair_runs_independently() {
    let mut rows = batch();
    rows.push(json!({"role":"user","content":"boundary"}));
    rows.extend(batch());
    assert_eq!(plain_run_end(&rows, 0), 0);
    assert_eq!(order_tool_results_by_call(&mut rows), 2);
    assert_eq!(plain_run_end(&rows, 0), 3);
    assert_eq!(plain_run_end(&rows, 4), 7);
    assert_eq!(rows[1]["content"], "first");
    assert_eq!(rows[2]["content"], "second");
    assert_eq!(rows[3]["role"], "user");
    assert_eq!(order_tool_results_by_call(&mut rows), 0);
}

#[test]
fn ambiguous_batches_remain_intact() {
    for (pointer, value) in [
        ("/0/tool_calls/1/id", json!("a")),
        ("/0/tool_calls/0/id", json!("b")),
        ("/0/tool_calls/0/id", json!("a|item")),
        ("/1/tool_call_id", json!("a")),
        ("/2/tool_name", json!("unrelated")),
        ("/2/_tool_call_uid", json!("uid-b")),
        ("/2/tool_call_id", json!("unknown")),
        ("/1/role", json!("user")),
    ] {
        let mut rows = Value::Array(batch());
        *rows.pointer_mut(pointer).unwrap() = value;
        let mut messages = rows.as_array().unwrap().clone();
        let before = messages.clone();
        assert_eq!(order_tool_results_by_call(&mut messages), 0, "{pointer}");
        assert_eq!(messages, before);
    }
}

#[test]
fn missing_extra_and_projected_results() {
    let mut rows = batch();
    rows.swap(1, 2);
    assert_eq!(plain_run_end(&rows[..2], 0), 0);
    rows.push(rows[1].clone());
    assert_eq!(plain_run_end(&rows, 0), 0);
    rows.pop();
    rows[1]["_projected_orphan"] = json!(true);
    assert_eq!(plain_run_end(&rows, 0), 0);
    assert_eq!(plain_run_end(&rows, usize::MAX), 0);
}

#[test]
fn bridge_names_for_history_only() {
    let mut rows = batch();
    rows.swap(1, 2);
    rows[0]["tool_calls"][0]["function"] =
        json!({"name":"tool_call","arguments":r#"{"calls":[{"name":"todo_list"}]}"#});
    assert_eq!(plain_run_end(&rows, 0), 3);
    rows[0]["tool_calls"][0]["function"]["arguments"] = json!({"name":"other"});
    assert_eq!(plain_run_end(&rows, 0), 0);
}

#[test]
fn envelopes_and_nested_json() {
    let legacy = normalize_tool_call_entries(&json!({"name":" todo ","arguments":" "})).unwrap();
    assert_eq!(legacy[0].arguments, json!({}));
    assert_eq!(legacy[0].name, "todo");
    let calls = json!([{"name":"one","arguments":"{\"n\":1}"},{"name":"two","arguments":null}]);
    let result = normalize_tool_call_entries(&json!({"calls":calls.to_string()})).unwrap();
    assert_eq!(result[0].arguments, json!({"n":1}));
    assert_eq!(result[1].arguments, json!({}));
    for bad in [
        json!({"calls":[]}),
        json!({"calls":"{"}),
        json!({"calls":[{"name":"ok"},{"name":"tool_call"}]}),
        json!({"name":"tool_search"}),
        json!({"name":"x","arguments":"[]"}),
    ] {
        assert!(normalize_tool_call_entries(&bad).is_err());
    }
}

#[test]
fn all_permutations_of_four_results() {
    let ids = ["a", "b", "c", "d"];
    for a in ids {
        for b in ids {
            for c in ids {
                for d in ids {
                    let sequence = [a, b, c, d];
                    let mut rows = vec![
                        json!({"role":"assistant","tool_calls":ids.map(|id|json!({"id":id}))}),
                    ];
                    rows.extend(sequence.map(|id| json!({"role":"tool","tool_call_id":id})));
                    let before = rows.clone();
                    let complete = ids.iter().all(|id| sequence.contains(id));
                    assert_eq!(
                        order_tool_results_by_call(&mut rows),
                        usize::from(complete && sequence != ids)
                    );
                    if complete {
                        assert_eq!(plain_run_end(&rows, 0), 5)
                    } else {
                        assert_eq!(before, rows)
                    }
                }
            }
        }
    }
}
