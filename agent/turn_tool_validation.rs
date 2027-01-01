use super::{
    message_sanitization::{
        deterministic_call_id, normalize_provider_tool_call_ids, uniquify_tool_call_ids,
    },
    tool_call_batches::sync_native_tool_ids,
};
use crate::session_rules::turns::coalesce_tool_call_id;
use serde_json::Value;
pub fn normalize_tool_args(raw: &Value) -> String {
    match raw {
        Value::Null => "{}".into(),
        Value::String(s) if s.trim().is_empty() => "{}".into(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}
/// Only fresh responses are repaired. Persisted call identities stay immutable.
pub fn repair_turn_tool_ids(
    msg: &mut Value,
    history: &[Value],
    held: &[String],
) -> Result<(), String> {
    let Some(calls) = msg.get_mut("tool_calls").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    if calls.len() > 32 {
        return Err("invalid or excessive tool calls".into());
    }
    let original: Vec<_> = calls
        .iter()
        .map(|c| coalesce_tool_call_id(c).to_owned())
        .collect();
    let mut seen = std::collections::HashSet::new();
    for id in &original {
        if !id.is_empty() && !seen.insert(id) {
            return Err("duplicate tool call ID in batch".into());
        }
    }
    let mut taken = held.to_vec();
    taken.extend(
        history
            .iter()
            .filter(|m| m["role"] == "assistant")
            .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
            .map(|c| coalesce_tool_call_id(c).to_owned()),
    );
    for (index, c) in calls.iter_mut().enumerate() {
        if !c.is_object() {
            return Err("invalid tool call batch".into());
        }
        if coalesce_tool_call_id(c).is_empty() {
            let f = &c["function"];
            let id = deterministic_call_id(
                f["name"].as_str().unwrap_or_default(),
                &normalize_tool_args(&f["arguments"]),
                index,
            );
            c["id"] = id.into();
        }
    }
    uniquify_tool_call_ids(calls, &taken);
    normalize_provider_tool_call_ids(calls);
    uniquify_tool_call_ids(calls, &taken);
    if original
        .iter()
        .zip(calls.iter())
        .any(|(old, c)| old != coalesce_tool_call_id(c))
    {
        let repaired = calls.clone();
        if let Some(data) = msg.get_mut("provider_data").filter(|d| d.is_object()) {
            sync_native_tool_ids(data, &original, &repaired)
        }
    }
    Ok(())
}
pub fn validate_tool_calls(calls: &[Value]) -> Result<(), String> {
    if calls.len() > 32 {
        return Err("invalid or excessive tool calls".into());
    }
    let mut ids = std::collections::HashSet::new();
    for c in calls {
        let id = coalesce_tool_call_id(c);
        if id.is_empty()
            || !ids.insert(id)
            || c["type"] != "function"
            || c["function"]["name"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err("invalid tool call batch".into());
        }
    }
    Ok(())
}

use super::turn_retry_receipt::{TurnReceipts, EXHAUSTED, REPAIRED};
use serde_json::json;

const NAME: &str = "invalid_tool_name";
const ARGS: &str = "invalid_tool_args";
const MAX_STRIKES: usize = 3;
const MAX_RECOVERIES: usize = 2;

// Only local tools with an actual dispatcher can be repaired. Do not use
// names advertised by a response, or the larger catalog of replay aliases.
const LOCAL_NAMES: &[&str] = &["todo_list", "todo"];

#[derive(Default)]
pub(crate) struct Validation {
    names: usize,
    arguments: usize,
    recoveries: usize,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Retry,
    Round(Vec<Slot>),
}

/// Arguments are decoded before *any* member is admitted. Rejections
/// occupy their original slots, including for a mixed batch.
#[derive(Debug, PartialEq)]
pub(crate) enum Slot {
    Run(Value),
    Reject(Value),
}

#[derive(Clone, Copy, PartialEq)]
enum Name {
    Local,
    Blank,
    Unknown,
}

fn rejected_argument(reason: &str) -> Slot {
    Slot::Reject(json!({"error":"Invalid tool arguments","message":reason,"executed":false}))
}

fn decode(text: &str) -> Result<Slot, String> {
    match serde_json::from_str::<Value>(text) {
        Ok(args) if args.is_object() => Ok(Slot::Run(args)),
        Ok(_) => Ok(rejected_argument("Tool arguments must be a JSON object.")),
        Err(_) if !text.trim_end().ends_with(['}', ']']) => {
            Err("truncated tool call arguments".into())
        }
        Err(err) => Ok(rejected_argument(&format!(
            "Invalid JSON at line {}, column {}. Send a complete JSON object.",
            err.line(),
            err.column()
        ))),
    }
}

fn normalize_batch(
    msg: &mut Value,
    selected: Option<&crate::tools::registry::Names>,
) -> Result<Vec<Name>, String> {
    let calls = msg
        .get_mut("tool_calls")
        .and_then(Value::as_array_mut)
        .filter(|v| !v.is_empty() && v.len() <= 32)
        .ok_or("invalid or excessive tool calls")?;
    let mut known = Vec::with_capacity(calls.len());
    let mut renamed = std::collections::HashMap::new();
    for call in calls.iter_mut() {
        if call["type"] != "function" || !call["function"].is_object() {
            return Err("invalid tool call batch".into());
        }
        let f = &mut call["function"];
        let name = match &f["name"] {
            Value::Null => "",
            Value::String(text) => text,
            _ => return Err("invalid tool call batch".into()),
        };
        let repaired = match selected {
            Some(names) => names.get(name).map(String::as_str),
            None => super::agent_runtime_helpers::repair_tool_call(name, LOCAL_NAMES),
        };
        known.push(if repaired.is_some() {
            Name::Local
        } else if name.trim().is_empty() {
            Name::Blank
        } else {
            Name::Unknown
        });
        let canonical = repaired.map(crate::session_rules::tool_call_entries::canonical_name);
        // Never coerce a malformed name to a runnable name. Preserve an
        // inert placeholder for a blank name so the tool result can replay.
        let replacement = canonical.or_else(|| name.trim().is_empty().then_some("unknown_tool"));
        let changed = replacement.is_some_and(|n| n != name);
        if let Some(n) = replacement {
            f["name"] = n.into();
        }
        f["arguments"] = normalize_tool_args(&f["arguments"]).into();
        if changed {
            renamed.insert(coalesce_tool_call_id(call).to_owned(), vec![call.clone()]);
        }
    }
    validate_tool_calls(calls)?;
    if !renamed.is_empty() {
        if let Some(data) = msg.get_mut("provider_data") {
            super::tool_call_batches::replace_native_tool_blocks(data, &renamed);
        }
    }
    Ok(known)
}

impl Validation {
    pub(crate) fn pending(&self) -> bool {
        self.names != 0 || self.arguments != 0 || self.recoveries != 0
    }

    #[cfg(test)]
    pub(crate) fn prepare(
        &mut self,
        msg: &mut Value,
        history: &[Value],
        receipts: &mut TurnReceipts,
    ) -> Result<Decision, String> {
        self.prepare_selected(msg, history, receipts, None)
    }
    pub(crate) fn prepare_selected(
        &mut self,
        msg: &mut Value,
        history: &[Value],
        receipts: &mut TurnReceipts,
        tools: Option<&super::turn_tool_round::RegisteredTools>,
    ) -> Result<Decision, String> {
        let selected = tools.map(|t| t.names());
        repair_turn_tool_ids(msg, history, &[])?;
        let known = normalize_batch(msg, selected)?;
        let calls = msg["tool_calls"].as_array().ok_or("missing tool batch")?;
        let any_local = known.contains(&Name::Local);
        if any_local {
            self.names = 0;
            receipts.resolve(NAME, REPAIRED);
        } else {
            self.names += 1;
            receipts.note_attempt(NAME, None, 0., str::to_owned);
            if self.names >= MAX_STRIKES {
                receipts.resolve(NAME, EXHAUSTED);
                return Err("invalid tool name retry limit reached".into());
            }
        }
        // Only collect withheld names if a call actually failed resolution.
        let catalog = std::cell::OnceCell::new();
        let mut slots = Vec::with_capacity(calls.len());
        let mut malformed = false;
        let mut reads = 0;
        let mut writes = false;
        for (index, call) in calls.iter().enumerate() {
            if known[index] != Name::Local {
                let (visible, registered) = catalog.get_or_init(|| {
                    let visible = selected
                        .cloned()
                        .unwrap_or_else(|| ["todo_list".to_string()].into());
                    let registered = tools.map(|t| t.registered_names()).unwrap_or_default();
                    (visible, registered)
                });
                let name = if known[index] == Name::Blank {
                    ""
                } else {
                    call["function"]["name"].as_str().unwrap_or_default()
                };
                let message = super::conversation_loop::invalid_tool_name_error_content(
                    name, visible, registered,
                );
                slots.push(Slot::Reject(
                    json!({"error":"tool not available","message":message,"executed":false}),
                ));
                continue;
            }
            let f = &call["function"];
            let slot = decode(f["arguments"].as_str().ok_or("missing tool arguments")?)?;
            match &slot {
                Slot::Reject(_) => malformed = true,
                // TodoStore only mutates when todos is non-null. Unknown
                // tools and future dispatchers never inherit this exception.
                Slot::Run(args)
                    if selected.is_none()
                        && f["name"] == "todo_list"
                        && args["todos"].is_null() =>
                {
                    reads += 1
                }
                Slot::Run(_) => writes = true,
            }
            slots.push(slot);
        }
        if !any_local {
            return Ok(Decision::Round(slots));
        }
        if !malformed || (reads > 0 && !writes && msg["finish_reason"] != "length") {
            self.arguments = 0;
            self.recoveries = 0;
            receipts.resolve(ARGS, REPAIRED);
            return Ok(Decision::Round(slots));
        }
        self.arguments += 1;
        let silent = self.arguments < MAX_STRIKES;
        let exhausted = !silent && self.recoveries >= MAX_RECOVERIES;
        receipts.note_attempt(
            ARGS,
            (silent || exhausted).then_some((msg["content"].as_str().unwrap_or_default(), "")),
            0.,
            super::think_scrubber::strip_think_blocks,
        );
        if silent {
            return Ok(Decision::Retry);
        }
        if exhausted {
            receipts.resolve(ARGS, EXHAUSTED);
            return Err("malformed_tool_call".into());
        }
        self.arguments = 0;
        self.recoveries += 1;
        for slot in &mut slots {
            if matches!(slot, Slot::Run(_)) {
                *slot = Slot::Reject(
                    json!({"error":"Skipped: another call had invalid JSON.","executed":false}),
                );
            }
        }
        Ok(Decision::Round(slots))
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ToolValidationVerdict {
        action: String,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>>,
        mixed_invalid_batch: bool,
    }
}

crate::native::inputs::fields! {
    Msg {
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        anthropic_content_blocks,
        bedrock_content_blocks,
    }
}

pub const MAX_MALFORMED_ARGS_RECOVERIES: usize = 2;

crate::native::inputs::selectors! {
    @module alternatives;
    Data {
        anthropic_content_blocks_or_bedrock_content_blocks ["anthropic_content_blocks", "bedrock_content_blocks"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
    }
}

#[cfg(test)]
mod validation_batch_tests {
    use super::*;

    fn call(name: &str, args: Value) -> Value {
        json!({"type":"function","function":{"name":name,"arguments":args}})
    }

    fn row(calls: Vec<Value>) -> Value {
        json!({"role":"assistant","tool_calls":calls})
    }

    fn check(msg: &mut Value) -> Result<Decision, String> {
        Validation::default().prepare(msg, &[], &mut TurnReceipts::default())
    }

    fn round(msg: &mut Value) -> Vec<Slot> {
        let Decision::Round(slots) = check(msg).unwrap() else {
            panic!("expected round")
        };
        slots
    }

    fn read() -> Value {
        call("todo_list", json!({}))
    }
    fn bad() -> Value {
        call("todo_list", json!("{broken}"))
    }
    fn write() -> Value {
        call("todo_list", json!({"todos":[]}))
    }
    fn named(name: &str) -> Value {
        row(vec![call(name, json!({}))])
    }

    #[test]
    fn casing_and_separators_are_equivalent() {
        for name in [
            "TODO_LIST",
            "todo-list",
            "TodoList",
            "todo list",
            "Todo_List",
            "todo",
            "TODO",
        ] {
            let mut m = named(name);
            assert_eq!(round(&mut m), [Slot::Run(json!({}))]);
            assert_eq!(m["tool_calls"][0]["function"]["name"], "todo_list");
        }
    }

    #[test]
    fn strips_at_most_two_tool_suffixes() {
        for name in [
            "TodoTool_tool",
            "todo-list-tool",
            "todo_list_tool_tool",
            "TodoListTool",
        ] {
            assert!(matches!(round(&mut named(name))[0], Slot::Run(_)));
        }
        assert!(matches!(
            round(&mut named("todo_tool_tool_tool"))[0],
            Slot::Reject(_)
        ));
    }

    #[test]
    fn trims_xml_attribute_spill_only_after_name() {
        for name in [
            r#"todo_list" parameter="todos"#,
            "todo_list>",
            "todo_list'attr",
            "todo<arg",
        ] {
            assert!(matches!(round(&mut named(name))[0], Slot::Run(_)));
        }
        assert!(matches!(
            round(&mut named("<todo_list>"))[0],
            Slot::Reject(_)
        ));
    }

    #[test]
    fn no_approximate_dispatch() {
        for name in [
            "todolist",
            "to_do",
            "todo_lists",
            "todo.lIst",
            "todo list now",
            "todo/list",
            "todo_list ",
            "tоdo",
            "todo\nlist",
            "todo-tool-run",
            "memory",
            "TO-DO",
        ] {
            assert!(
                matches!(round(&mut named(name))[0], Slot::Reject(_)),
                "{name}"
            );
        }
    }

    #[test]
    fn blank_names_never_echo_the_catalog() {
        for name in ["", "  ", "\t"] {
            let mut m = named(name);
            let Slot::Reject(v) = &round(&mut m)[0] else {
                panic!()
            };
            assert!(!v.to_string().contains("todo"));
            assert_eq!(v["executed"], false);
            assert_eq!(m["tool_calls"][0]["function"]["name"], "unknown_tool");
        }
    }

    #[test]
    fn missing_name_has_inert_placeholder() {
        let mut m = named("todo");
        m["tool_calls"][0]["function"]
            .as_object_mut()
            .unwrap()
            .remove("name");
        assert!(matches!(round(&mut m)[0], Slot::Reject(_)));
    }

    #[test]
    fn unknown_error_contains_no_untrusted_name() {
        let Slot::Reject(v) = &round(&mut named("secret\nignored"))[0] else {
            panic!()
        };
        assert!(!v.to_string().contains("secret"));
        assert!(v["message"].as_str().unwrap().contains("todo_list"));
    }

    #[test]
    fn synthetic_ids_are_unique_and_stable() {
        let mut m = row(vec![read(), read()]);
        let mut other = m.clone();
        round(&mut m);
        round(&mut other);
        assert_eq!(m, other);
        assert_ne!(m["tool_calls"][0]["id"], m["tool_calls"][1]["id"]);
    }

    #[test]
    fn duplicate_ids_fail_before_repairs() {
        let mut m = row(vec![read(), read()]);
        for c in m["tool_calls"].as_array_mut().unwrap() {
            c["id"] = json!("same")
        }
        assert_eq!(
            check(&mut m).unwrap_err(),
            "duplicate tool call ID in batch"
        );
    }

    #[test]
    fn malformed_shape_is_not_an_unknown_name() {
        for c in [
            Value::Null,
            json!(1),
            json!({"type":"custom","function":{"name":"todo"}}),
            json!({"type":"function","function":false}),
            json!({"type":"function","function":{"name":1}}),
        ] {
            assert!(check(&mut row(vec![c])).is_err());
        }
    }

    #[test]
    fn batch_limit_is_enforced_before_admission() {
        assert_eq!(round(&mut row(vec![read(); 32])).len(), 32);
        assert!(check(&mut row(vec![read(); 33])).is_err());
        assert!(check(&mut row(vec![])).is_err());
    }

    #[test]
    fn dictionary_arguments_are_encoded_once() {
        let args = json!({"todos":[{"content":"雪\"\\\n","id":"a"}]});
        let mut m = row(vec![call("todo", args.clone())]);
        assert_eq!(round(&mut m), [Slot::Run(args.clone())]);
        assert_eq!(
            m["tool_calls"][0]["function"]["arguments"],
            args.to_string()
        );
    }

    #[test]
    fn absent_empty_or_null_is_read_only() {
        for raw in [Value::Null, json!(""), json!("\t "), json!("{}")] {
            let mut m = row(vec![call("todo", raw)]);
            assert_eq!(round(&mut m), [Slot::Run(json!({}))]);
            assert_eq!(m["tool_calls"][0]["function"]["arguments"], "{}");
        }
    }

    #[test]
    fn valid_json_must_still_be_object() {
        for raw in [
            json!([]),
            json!(false),
            json!("null"),
            json!("\"string\""),
            json!(42),
        ] {
            assert_eq!(
                check(&mut row(vec![call("todo", raw)])).unwrap(),
                Decision::Retry
            );
        }
    }

    #[test]
    fn unclosed_input_aborts_the_whole_batch() {
        for raw in ["{", "[1,", "{\"x\":", "partial", "{x} extra"] {
            let mut m = row(vec![read(), call("todo", json!(raw)), write()]);
            assert_eq!(check(&mut m).unwrap_err(), "truncated tool call arguments");
        }
    }

    #[test]
    fn closed_but_invalid_json_is_recoverable() {
        for s in ["{bad}  ", "{,}", "[oops]\n"] {
            assert_eq!(
                check(&mut row(vec![call("todo", json!(s))])).unwrap(),
                Decision::Retry
            );
        }
    }

    #[test]
    fn invalid_unknown_arguments_do_not_poison_a_local_call() {
        let mut m = row(vec![call("external", json!("{")), write()]);
        assert!(matches!(
            &round(&mut m)[..],
            [Slot::Reject(_), Slot::Run(_)]
        ));
    }

    #[test]
    fn invalid_read_sibling_is_isolated() {
        let mut m = row(vec![read(), bad(), read()]);
        let slots = round(&mut m);
        assert!(matches!(
            &slots[..],
            [Slot::Run(_), Slot::Reject(_), Slot::Run(_)]
        ));
        let Slot::Reject(v) = &slots[1] else { panic!() };
        assert!(!v.to_string().contains("broken"));
        assert_eq!(v["executed"], false);
    }

    #[test]
    fn any_write_blocks_read_salvage() {
        for calls in [
            vec![write(), bad()],
            vec![bad(), read(), write()],
            vec![write(), read(), bad()],
        ] {
            assert_eq!(check(&mut row(calls)).unwrap(), Decision::Retry);
        }
    }

    #[test]
    fn length_never_salvages_reads() {
        let mut m = row(vec![bad(), read()]);
        m["finish_reason"] = json!("length");
        assert_eq!(check(&mut m).unwrap(), Decision::Retry);
    }

    #[test]
    fn unknown_and_bad_and_skipped_are_distinct() {
        let mut v = Validation::default();
        let mut r = TurnReceipts::default();
        let mut m = row(vec![bad(), write(), call("not_here", Value::Null)]);
        for _ in 0..2 {
            assert_eq!(v.prepare(&mut m, &[], &mut r).unwrap(), Decision::Retry);
        }
        let Decision::Round(slots) = v.prepare(&mut m, &[], &mut r).unwrap() else {
            panic!()
        };
        let errors: Vec<_> = slots
            .iter()
            .map(|s| match s {
                Slot::Reject(v) => v["error"].as_str().unwrap(),
                _ => panic!("no dispatch"),
            })
            .collect();
        assert_eq!(errors[0], "Invalid tool arguments");
        assert!(errors[1].starts_with("Skipped"));
        assert_eq!(errors[2], "tool not available");
    }

    #[test]
    fn unknown_name_strikes_apply_per_response() {
        let mut v = Validation::default();
        let mut r = TurnReceipts::default();
        for _ in 0..2 {
            v.prepare(&mut row(vec![call("x", json!({})); 8]), &[], &mut r)
                .unwrap();
        }
        assert!(v.prepare(&mut named("x"), &[], &mut r).is_err());
    }

    #[test]
    fn mixed_batch_clears_name_strikes() {
        let mut v = Validation::default();
        let mut r = TurnReceipts::default();
        for _ in 0..4 {
            v.prepare(&mut named("x"), &[], &mut r).unwrap();
            assert!(v.pending());
            v.prepare(&mut row(vec![call("x", json!({})), read()]), &[], &mut r)
                .unwrap();
            assert!(!v.pending());
        }
    }

    #[test]
    fn good_call_resets_both_argument_counters() {
        let mut v = Validation::default();
        let mut r = TurnReceipts::default();
        for _ in 0..8 {
            v.prepare(&mut row(vec![bad()]), &[], &mut r).unwrap();
        }
        assert_eq!((v.arguments, v.recoveries), (2, 2));
        v.prepare(&mut named("todo"), &[], &mut r).unwrap();
        assert!(!v.pending());
        assert_eq!(
            v.prepare(&mut row(vec![bad()]), &[], &mut r).unwrap(),
            Decision::Retry
        );
    }

    #[test]
    fn nine_invalid_responses_have_two_feedback_rounds() {
        let mut v = Validation::default();
        let mut r = TurnReceipts::default();
        for i in 1..=9 {
            let d = v.prepare(&mut row(vec![bad()]), &[], &mut r);
            match i {
                3 | 6 => assert!(matches!(d, Ok(Decision::Round(_)))),
                9 => assert_eq!(d.unwrap_err(), "malformed_tool_call"),
                _ => assert_eq!(d.unwrap(), Decision::Retry),
            }
        }
    }

    #[test]
    fn history_id_collision_and_rename_update_both_sidecars() {
        let mut m = named("TodoList");
        m["tool_calls"][0]["id"] = json!("old");
        let history = [m.clone()];
        m["provider_data"] = json!({
            "anthropic_content_blocks":[{"type":"thinking","signature":"keep"},{"type":"tool_use","id":"old","name":"TodoList","input":{}}],
            "bedrock_content_blocks":[{"toolUse":{"toolUseId":"old","name":"TodoList","input":{}}}]
        });
        Validation::default()
            .prepare(&mut m, &history, &mut TurnReceipts::default())
            .unwrap();
        let id = &m["tool_calls"][0]["id"];
        assert_ne!(id, "old");
        let data = &m["provider_data"];
        let a = &data["anthropic_content_blocks"][1];
        let b = &data["bedrock_content_blocks"][0]["toolUse"];
        assert_eq!(&a["id"], id);
        assert_eq!(&b["toolUseId"], id);
        assert_eq!(a["name"], "todo_list");
        assert_eq!(a["name"], b["name"]);
        assert_eq!(data["anthropic_content_blocks"][0]["signature"], "keep");
        assert_eq!(history[0]["tool_calls"][0]["id"], "old");
    }
}
