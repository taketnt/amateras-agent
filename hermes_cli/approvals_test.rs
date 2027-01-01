//! Offline policy explanation. This module cannot grant approval or execute commands.
use crate::approval::{
    allowlist_file::allowlist_of,
    detection::{ansi_c, patterns, wrappers},
    floors,
    tool_policy::{Decision, Policy},
};
use serde_json::{json, Value};
use std::fmt::Write;
pub const EXIT_ALLOW: i32 = 0;
pub const EXIT_USAGE: i32 = 1;
pub const EXIT_ASK: i32 = 2;
pub const EXIT_DENY: i32 = 3;
type Output = Result<String, (i32, String)>;

pub fn evaluate_command(command: &str, env_type: &str, config: &Value) -> Value {
    let mut variants =
        wrappers::hardline_detection_variants(command).unwrap_or_else(|_| vec![command.into()]);
    if let Ok(v) = ansi_c::expand_ansi_c_quotes(command) {
        if !variants.contains(&v) {
            variants.push(v);
        }
    }
    let result = |verdict: &str, code: i32, rule: Option<&str>, detail: &str| {
        json!({"command":command,"env_type":env_type,"verdict":verdict,"exit_code":code,"rule":rule,
            "detail":detail,"normalized_variants":variants})
    };
    let empty = json!({});
    let policy = if config.is_object() {
        config.get("approvals").unwrap_or(&empty)
    } else {
        &Value::Null
    };
    for v in &variants {
        if let Some(rule) = patterns::detect_hardline_command(v) {
            return result(
                "hardline-deny",
                EXIT_DENY,
                Some(rule),
                "Matches an unconditional command restriction.",
            );
        }
    }
    for v in &variants {
        if let Some(rule) = floors::match_user_deny_rule(v, policy) {
            let detail = if rule == floors::POLICY_UNVERIFIED {
                "Cannot verify approvals.deny. Check the configuration."
            } else {
                "Matches an approvals.deny rule."
            };
            return result("user-deny", EXIT_DENY, Some(&rule), detail);
        }
    }
    let keys = patterns::detect_content_rule_keys(command);
    if patterns::classify(command) == Decision::Deny || keys.contains(&"parser_limit") {
        return result(
            "hardline-deny",
            EXIT_DENY,
            Some(floors::PARSER_LIMIT),
            "Refused by the local command guard.",
        );
    }
    if let Some(rule) = keys.iter().find(|key| key.starts_with("unresolved_")) {
        return if policy["mode"] == "off" || policy["yolo"] == true {
            result(
                "scan-incomplete-deny",
                EXIT_DENY,
                Some(rule),
                "Incomplete scan without an interactive reviewer.",
            )
        } else {
            result(
                "ask-approval",
                EXIT_ASK,
                Some(rule),
                "Incomplete scan. A human must review this attempt individually.",
            )
        };
    }
    if floors::check_command(command, policy).is_err() {
        return result(
            "hardline-deny",
            EXIT_DENY,
            None,
            "Refused by the command policy.",
        );
    }
    let allow = allowlist_of(config);
    if floors::matching_permanent_allowlist_entry(command, allow.iter().map(String::as_str))
        .is_some()
    {
        return result(
            "allow",
            EXIT_ALLOW,
            None,
            "Matches command_allowlist in the supplied configuration.",
        );
    }
    if let Some(key) = keys.first() {
        return result(
            "ask-approval",
            EXIT_ASK,
            Some(key),
            "A command guard requires interactive approval.",
        );
    }
    if super::approvals_suggest::container_lifecycle(command) {
        return result(
            "ask-approval",
            EXIT_ASK,
            Some(super::approvals_suggest::LIFECYCLE),
            "Container lifecycle operation requires approval.",
        );
    }
    result(
        "allow",
        EXIT_ALLOW,
        None,
        "No local command rule matched. Execution still requires host authorization.",
    )
}
fn decision(d: Decision) -> &'static str {
    match d {
        Decision::Allow => "allow",
        Decision::Ask => "ask",
        Decision::Deny => "deny",
    }
}
pub fn explain_tool_call(
    name: &str,
    mut args: Value,
    config: &Value,
    schemas: &Value,
) -> Result<Value, String> {
    if !args.is_object() {
        return Err("--args must be a JSON object".into());
    }
    let schema = &schemas[name];
    let params = schema
        .get("parameters")
        .or_else(|| schema.pointer("/function/parameters"))
        .unwrap_or(schema);
    crate::tools::arg_coercion::coerce_tool_args(params, &mut args, false);
    let empty = json!({});
    let approvals = config.get("approvals").unwrap_or(&empty);
    let map = approvals.get("tools").unwrap_or(&empty);
    let parsed = Policy::parse(map);
    if !config.is_object() || !approvals.is_object() || parsed.is_err() {
        return Ok(
            json!({"invocation":name,"verdict":"deny","deciding_rules":[],"matched":[],"detail":"Invalid tool policy."}),
        );
    }
    let verdict = decision(parsed.map_err(String::from)?.evaluate(name, &args));
    let mut matched = Vec::new();
    let mut deciding = Vec::new();
    for (rule, raw) in map.as_object().into_iter().flatten() {
        // A single Ask probe distinguishes explicit Allow from the default unmatched Allow.
        let test = Policy::parse(&json!({(rule):"ask"})).map_err(String::from)?;
        if test.evaluate(name, &args) == Decision::Ask {
            let verb = raw.as_str().unwrap_or_default().trim().to_lowercase();
            matched.push(json!({"rule":rule,"verb":verb}));
            if verb == verdict {
                deciding.push(rule);
            }
        }
    }
    let detail = if matched.is_empty() {
        "No matching approvals.tools rule."
    } else {
        "The strictest matching approvals.tools rule wins."
    };
    Ok(
        json!({"invocation":name,"verdict":verdict,"deciding_rules":deciding,"matched":matched,"detail":detail}),
    )
}
fn render(v: &Value, tool: bool, code: i32) -> String {
    let field = |k: &str| v[k].as_str().unwrap_or_default();
    let mut out = if tool {
        format!("tool    : {}\n", field("invocation"))
    } else {
        format!(
            "command : {}\nenv-type: {}\n",
            field("command"),
            field("env_type")
        )
    };
    let _ = writeln!(out, "verdict : {}  (exit {code})", field("verdict"));
    let rule = if tool {
        v["deciding_rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        field("rule").to_owned()
    };
    if !rule.is_empty() {
        let _ = writeln!(out, "rule    : {rule}");
    }
    let _ = writeln!(out, "detail  : {}", field("detail"));
    if tool {
        out.push_str(
            "matching approvals.tools rules (strictest wins: deny, then ask, then allow):\n",
        );
        if v["matched"].as_array().is_none_or(Vec::is_empty) {
            out.push_str("  - (none): -\n");
        }
        for r in v["matched"].as_array().into_iter().flatten() {
            let _ = writeln!(
                out,
                "  - {}: {}",
                r["rule"].as_str().unwrap_or_default(),
                r["verb"].as_str().unwrap_or_default()
            );
        }
    } else {
        out.push_str("normalized trace (variants the detectors evaluated):\n");
        for raw in v["normalized_variants"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let _ = writeln!(out, "  - {raw}");
        }
    }
    out
}
pub fn run(words: &[&str], config: &Value, schemas: &Value) -> Output {
    let usage="usage: amateras approvals test [--json] [--env-type TYPE] -- COMMAND... | --tool NAME [--args JSON]";
    let fail = |msg: &str| (EXIT_USAGE, msg.to_owned());
    let mut tool = None;
    let mut raw = None;
    let mut env_type = "local";
    let mut as_json = false;
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        if word == "--" {
            i += 1;
            break;
        }
        if !word.starts_with('-') {
            break;
        }
        i += 1;
        let (flag, inline) = word
            .split_once('=')
            .map_or((word, None), |(k, v)| (k, Some(v)));
        if flag == "--json" && inline.is_none() {
            as_json = true;
            continue;
        }
        if matches!(flag, "--help" | "-h") {
            return Ok(usage.into());
        }
        let value = if let Some(v) = inline {
            v
        } else {
            let v = *words.get(i).ok_or_else(|| fail(usage))?;
            i += 1;
            v
        };
        match flag {
            "--tool" if !value.trim().is_empty() => tool = Some(value),
            "--args" => raw = Some(value),
            "--env-type" => env_type = value,
            _ => return Err(fail(usage)),
        }
    }
    let (v, code) = if let Some(name) = tool {
        if i < words.len() {
            return Err(fail(
                "pass either --tool NAME [--args JSON] or a command, not both",
            ));
        }
        let args = serde_json::from_str(raw.unwrap_or("{}"))
            .map_err(|_| fail("--args must be a JSON object"))?;
        let v = explain_tool_call(name, args, config, schemas).map_err(|e| fail(&e))?;
        let code = match v["verdict"].as_str() {
            Some("allow") => EXIT_ALLOW,
            Some("ask") => EXIT_ASK,
            _ => EXIT_DENY,
        };
        (v, code)
    } else {
        if raw.is_some() || i == words.len() {
            return Err(fail(usage));
        }
        let v = evaluate_command(&words[i..].join(" "), env_type, config);
        let code = v["exit_code"].as_i64().unwrap_or(3) as i32;
        (v, code)
    };
    let out = if as_json {
        v.to_string()
    } else {
        render(&v, tool.is_some(), code)
    };
    if code == 0 {
        Ok(out)
    } else {
        Err((code, out))
    }
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE",
        InputType::Flag,
        None,
    )]
};

crate::native::inputs::required! {
    Row {
        rule,
        verb,
    }
    Verdict {
        command,
        deciding_rules,
        detail,
        env_type,
        exit_code,
        invocation,
        matched,
        normalized_variants,
        rule,
        verdict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_decision_is_not_a_grant() {
        let cfg = json!({"approvals":{"tools":{"send*":"allow","send(target=team*)":"ask","send(target=team1)":"deny"}}});
        let v = explain_tool_call("send", json!({"target":"team1"}), &cfg, &Value::Null).unwrap();
        assert_eq!(v["matched"].as_array().unwrap().len(), 3);
        assert_eq!(v["verdict"], "deny");
        assert_eq!(
            run(&["--tool", "send", "--args", "[]"], &cfg, &Value::Null)
                .unwrap_err()
                .0,
            EXIT_USAGE
        );
        assert_eq!(
            run(&["--tool", "send", "--", "pwd"], &cfg, &Value::Null)
                .unwrap_err()
                .0,
            EXIT_USAGE
        );
    }
    #[test]
    fn user_deny_precedes_permanent_allow() {
        let cfg = json!({"approvals":{"deny":["echo *"]},"command_allowlist":["echo *"]});
        assert_eq!(
            run(&["--", "echo", "ok"], &cfg, &Value::Null)
                .unwrap_err()
                .0,
            EXIT_DENY
        );
        assert_eq!(
            evaluate_command("pwd", "local", &Value::Null)["verdict"],
            "user-deny"
        );
    }
}
