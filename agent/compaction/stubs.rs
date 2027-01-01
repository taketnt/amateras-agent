//! Compact tool results while preserving refusal and uncertain-effect evidence.
use serde_json::Value;
use std::collections::HashMap;

pub const PRUNE_MIN_CHARS: usize = 200;
pub const SKILL_PRUNED_MARKER_PREFIX: &str = "[SKILL_PRUNED:";
const UNKNOWN: &str = "effect unknown; check before repeating";

fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn marker(missing: usize, total: usize) -> String {
    format!("⟪AMATERAS-CONTEXT-COMPRESSION: {} of {} chars omitted here by Amateras's context compressor.⟫", number(missing), number(total))
}

fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

pub fn elide(text: &str, limit: usize) -> String {
    let n = text.chars().count();
    if n <= limit {
        return text.to_owned();
    }
    let kept = head(text, limit.saturating_sub(marker(n, n).chars().count()));
    let kept = kept.trim_end();
    format!("{kept}{}", marker(n - kept.chars().count(), n))
}

pub fn elide_middle(text: &str, first: usize, last: usize) -> String {
    let n = text.chars().count();
    if n <= first.saturating_add(last) {
        return text.into();
    }
    format!(
        "{}{}{}",
        head(text, first),
        marker(n - first - last, n),
        text.chars().skip(n - last).collect::<String>()
    )
}

fn unwrap_result(s: &str) -> &str {
    if s.starts_with("<untrusted_tool_result source=\"") {
        if let Some((_, body)) = s.split_once("\n\n") {
            return body.strip_suffix("\n</untrusted_tool_result>").unwrap_or(s);
        }
    }
    s
}

fn payload(s: &str) -> Value {
    let mut stream = serde_json::Deserializer::from_str(s).into_iter::<Value>();
    if let Some(Ok(v)) = stream.next() {
        let tail = &s[stream.byte_offset()..];
        if tail.trim().is_empty()
            || tail.starts_with("\n\n[Tool loop warning: ")
            || tail.starts_with("\n\n[Tool loop hard stop: ")
        {
            return v;
        }
    }
    Value::Null
}

pub fn is_outcome_stub(s: &str) -> bool {
    s.starts_with('[')
        && s.contains("] ")
        && s.chars().count() < 400
        && ([
            " FAILED",
            ", not run",
            " INTERRUPTED, did not complete",
            UNKNOWN,
        ]
        .iter()
        .any(|x| s.ends_with(*x))
            || s.contains(" BLOCKED, not run; the user did NOT consent"))
}

pub fn unfinished_outcome(name: &str, content: &str, disposition: Option<&str>) -> Option<String> {
    let body = unwrap_result(content);
    let p = payload(body);
    let e = p["error"].as_str().unwrap_or_default();
    let first = body.split(']').next().unwrap_or("");
    let outcome = if body.starts_with("[Tool execution skipped — ")
        || (body.starts_with("[Tool execution cancelled") && !first.contains(" was abandoned: "))
        || e == "tool_dispatch_interrupted"
    {
        "CANCELLED, not run".into()
    } else if body.starts_with("[Orphan recovery: ") && first.contains("read-only tool") {
        "INTERRUPTED, did not complete".into()
    } else if body.starts_with("Error executing tool: ") {
        format!("FAILED, {UNKNOWN}")
    } else if body.starts_with("Error executing tool '")
        && !head(body, 200).contains("': timed out after ")
    {
        "FAILED".into()
    } else if body.starts_with("Error executing tool '")
        || (name == "execute_code" && p["status"] == "timeout")
        || [
            "MCP call failed: TimeoutError:",
            "MCP call failed: MCPError: Request 'tools/call' timed out",
            "browser-use exec timed out after ",
            "CDP call timed out after ",
            "CDP call via supervisor failed: TimeoutError:",
        ]
        .iter()
        .any(|x| e.starts_with(*x))
    {
        format!("TIMED OUT, {UNKNOWN}")
    } else if [
        "[Tool execution interrupted",
        "[Tool execution cancelled",
        "[Orphan recovery: ",
    ]
    .iter()
    .any(|x| body.starts_with(*x))
        || (name == "execute_code" && p["status"] == "interrupted")
        || p["outcome_uncertain"] == true
        || e.starts_with("MCP call interrupted: ")
        || e.starts_with("Tool execution cancelled. ")
        || (e.starts_with("MCP call failed: RuntimeError: MCP tools/call ")
            && e.contains(" teardown; ")
            && e.contains("verify its effect before re-invoking"))
        || (name.starts_with("browser_")
            && p["code"] == "human_has_control"
            && e.starts_with("A human took over"))
    {
        format!("INTERRUPTED, {UNKNOWN}")
    } else {
        return (disposition == Some("unknown")).then(|| UNKNOWN.to_string());
    };
    let label = outcome.split(',').next().unwrap_or("");
    match disposition {
        Some("unknown") => Some(format!("{label}, {UNKNOWN}")),
        Some("none") if outcome == "FAILED" || outcome.ends_with(UNKNOWN) => {
            Some(format!("{label}, not run"))
        }
        _ => Some(outcome),
    }
}

pub fn stub_arguments(args: &Value) -> String {
    let mut result = String::new();
    for (k, v) in args.as_object().into_iter().flatten() {
        let lower = k.to_ascii_lowercase();
        let preview = if ["password", "token", "secret", "api_key", "authorization"]
            .iter()
            .any(|s| lower.contains(*s))
        {
            "[redacted]".to_string()
        } else {
            head(
                &v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
                    .lines()
                    .collect::<Vec<_>>()
                    .join(" "),
                40,
            )
        };
        result.push_str(&format!(" {k}={preview}"));
        if result.len() >= 480 {
            break;
        }
    }
    head(&result, 120)
}

pub fn search_stub(args: &Value, content: &str) -> String {
    let p = payload(unwrap_result(content));
    let count = match p["total_count"].as_u64() {
        Some(n) if p["total_count_is_lower_bound"] == true => format!("at least {n}"),
        Some(n) => n.to_string(),
        None => "?".into(),
    };
    format!(
        "[search_files] {} search for '{}' in {} -> {} matches{}",
        args["target"].as_str().unwrap_or("content"),
        args["pattern"].as_str().unwrap_or("?"),
        args["path"].as_str().unwrap_or("."),
        count,
        if p["truncated"] == true {
            " (truncated)"
        } else {
            ""
        }
    )
}

pub fn terminal_stub(args: &Value, content: &str, line_count: usize) -> String {
    let cmd = args["command"]
        .as_str()
        .unwrap_or("")
        .lines()
        .collect::<Vec<_>>()
        .join(" ");
    let cmd = if cmd.chars().count() > 80 {
        head(&cmd, 77) + "..."
    } else {
        cmd
    };
    let p = payload(content);
    let mut stub;
    let detail;
    let sep;
    if p["executed"] == false {
        stub = format!("[terminal] did not run `{cmd}`");
        detail = p["error"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        sep = " | ";
    } else {
        let exit = p["exit_code"]
            .as_i64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".into());
        let output = p["output"].as_str();
        let n = output.map_or(line_count, |s| s.lines().count());
        stub = format!(
            "[terminal] ran `{cmd}` -> exit {exit}, {n} {} output",
            if n == 1 { "line" } else { "lines" }
        );
        if exit == "?" || exit == "0" {
            return stub;
        }
        detail = output
            .unwrap_or("")
            .lines()
            .rev()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .into();
        sep = " | last: ";
    }
    let room = 199usize.saturating_sub(stub.chars().count() + sep.len());
    if room >= 20 && !detail.is_empty() {
        stub.push_str(sep);
        stub.push_str(&head(&detail, room.min(120)));
    }
    stub
}

fn clarify_stub(payload: &Value) -> String {
    let mut answers = Vec::new();
    let entries = payload["responses"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(payload));
    for entry in entries {
        let legacy = entry.get("status").is_none();
        if !legacy && entry["status"] != "answered" {
            continue;
        }
        let field = &entry["user_response"];
        let values = field
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(field));
        let mut in_notice = false;
        for answer in values
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let s = answer.trim();
            if legacy {
                if s.starts_with("[oneshot mode: no user available.")
                    || s.starts_with("[single-query mode: no user available to answer ")
                {
                    in_notice = true;
                }
                if in_notice {
                    in_notice = !s.ends_with(']');
                    continue;
                }
                if s == "The user cancelled. Use your best judgement to proceed."
                    || [
                        "The user did not provide a response",
                        "[user did not respond",
                        "[clarify prompt could not be delivered",
                        "[oneshot mode:",
                    ]
                    .iter()
                    .any(|prefix| s.starts_with(prefix))
                {
                    continue;
                }
            }
            answers.push(Value::from(answer).to_string());
        }
    }
    let serialized = match answers.as_slice() {
        [] => return "[clarify] asked user a question".into(),
        [only] => only.clone(),
        _ => format!("[{}]", answers.join(", ")),
    };
    elide(
        &format!("[clarify] user responded: {serialized}"),
        PRUNE_MIN_CHARS - 1,
    )
}

pub fn summarize_tool_result(
    name: &str,
    args: &Value,
    content: &str,
    disposition: Option<&str>,
) -> String {
    let body = unwrap_result(content);
    let p = payload(body);
    let error = p["error"].as_str().unwrap_or("").trim_start();
    let path = args["path"].as_str().unwrap_or("?");
    let outcome = if p["status"] == "pending_approval" {
        Some("awaiting the user's approval, not run".to_string())
    } else if p["status"] == "blocked"
        || error.starts_with("BLOCKED")
        || body.trim_start().starts_with("BLOCKED")
    {
        Some(if body.contains("NOT consented") {"BLOCKED, not run; the user did NOT consent, do not retry or reach the same outcome another way"}else{"BLOCKED, not run"}.into())
    } else {
        unfinished_outcome(name, content, disposition)
    };
    if let Some(o) = outcome {
        let target = args["command"]
            .as_str()
            .or_else(|| args["path"].as_str())
            .unwrap_or("");
        let suffix = if target.is_empty() {
            String::new()
        } else {
            format!(" `{}`", head(target, 60))
        };
        return format!("[{name}]{suffix} {o}");
    }
    let n = number(content.chars().count());
    let failed =
        p["success"] == false || !error.is_empty() || p["error"] == true || p["error"].is_object();
    if failed && (name != "terminal" || p["executed"] != false) {
        let reason = if body == content && !error.is_empty() {
            format!(
                ": {}",
                head(&error.split_whitespace().collect::<Vec<_>>().join(" "), 80)
            )
        } else {
            String::new()
        };
        return format!(
            "[{name}]{} FAILED{reason}",
            if path == "?" {
                String::new()
            } else {
                format!(" {path}")
            }
        );
    }
    match name {
        "terminal" => terminal_stub(args, content, content.lines().count()),
        "search_files" => search_stub(args, content),
        "read_file" => format!(
            "[read_file] read {path} from line {} ({n} chars)",
            args["offset"].as_u64().unwrap_or(1)
        ),
        "write_file" => format!(
            "[write_file] wrote to {path} ({} lines)",
            args["content"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| s.split('\n').count().to_string())
                .unwrap_or_else(|| "?".into())
        ),
        "clarify" => clarify_stub(&p),
        "web_extract" => {
            let urls = args["urls"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let first = urls
                .first()
                .and_then(|url| {
                    url.as_str()
                        .or_else(|| url["url"].as_str())
                        .or_else(|| url["href"].as_str())
                })
                .unwrap_or("?");
            let more = if urls.len() > 1 {
                format!(" (+{} more)", urls.len() - 1)
            } else {
                String::new()
            };
            format!("[web_extract] {first}{more} ({n} chars)")
        }
        "execute_code" => {
            let code = args["code"].as_str().unwrap_or("");
            let mut preview = head(code, 60).replace('\n', " ");
            if code.chars().nth(60).is_some() {
                preview.push_str("...");
            }
            format!(
                "[execute_code] `{preview}` ({} lines output)",
                content.lines().count()
            )
        }
        "process_manage" => {
            let mut stub = format!(
                "[process] {} session={}",
                args["action"].as_str().unwrap_or("?"),
                args["session_id"].as_str().unwrap_or("?")
            );
            if let Some(code) = p["exit_code"]
                .as_i64()
                .filter(|code| *code != 0 && p["completion_reason"] != "killed")
            {
                stub.push_str(&format!(" FAILED: exit code {code}"));
            }
            stub
        }
        "cronjob_manage" => {
            let job = &p["job"];
            let mut stub = format!("[cronjob] {}", args["action"].as_str().unwrap_or("?"));
            let skipped = &job["execution_skipped"];
            if !job["execution_error"].is_null()
                || (skipped.is_null() && job["execution_success"] == false)
            {
                stub.push_str(" FAILED");
                if let Some(reason) = job["execution_error"].as_str() {
                    stub.push_str(&format!(": {}", head(reason, 80)));
                }
            } else if !skipped.is_null() {
                stub.push_str(" SKIPPED");
                if let Some(reason) = skipped.as_str() {
                    stub.push_str(&format!(": {}", head(reason, 80)));
                }
            }
            stub
        }
        "skill_manage" => {
            let ops = args["operations"]
                .as_array()
                .filter(|ops| !ops.is_empty())
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(args));
            let mut summary = ops
                .iter()
                .filter(|op| op.is_object())
                .take(3)
                .map(|op| {
                    format!(
                        "{} {}",
                        op["action"].as_str().unwrap_or("?"),
                        op["name"].as_str().unwrap_or("?")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            if ops.len() > 3 {
                summary.push_str(&format!(" (+{} more)", ops.len() - 3));
            }
            format!("[skill_manage] {summary} ({n} chars)")
        }
        "skills_list" => {
            let scope = args["category"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!(" category={s}"))
                .unwrap_or_default();
            let listed = p["count"]
                .as_u64()
                .map(|c| format!(" {c} skills"))
                .unwrap_or_default();
            format!("[skills_list]{scope}{listed} ({n} chars)")
        }
        "web_search" => format!(
            "[web_search] query='{}' ({n} chars result)",
            args["query"].as_str().unwrap_or("?")
        ),
        "skill_view" => format!(
            "[SKILL_PRUNED: content lost in compression; reload with skill_view(name='{}')]",
            args["name"].as_str().unwrap_or("?")
        ),
        "memory" => format!(
            "[memory] {} on {}",
            args["action"].as_str().unwrap_or("?"),
            args["target"].as_str().unwrap_or("?")
        ),
        "todo_list" => "[todo] updated task list".into(),
        _ => format!("[{name}]{} ({n} chars result)", stub_arguments(args)),
    }
}

pub fn would_proactively_prune(threshold: usize, tokens: Option<usize>) -> bool {
    threshold > 0 && tokens.is_none_or(|t| t >= threshold)
}

pub fn note_projection_committed(prompt: &mut usize, real: &mut usize, credit: usize) {
    if *prompt > 0 && *prompt != *real {
        *prompt = 0;
    } else if *prompt > 0 {
        *prompt = prompt.saturating_sub(credit).max(1);
    }
    if *real > 0 {
        *real = real.saturating_sub(credit).max(1);
    }
}

/// Keep the pending tool round and caller-protected suffix intact. Row indexes never change.
pub fn prune_tool_results_only(
    rows: &mut [Value],
    protect_from: usize,
    protected_skills: &[String],
) -> usize {
    let mut calls = HashMap::new();
    let mut changed = 0;
    let end = rows
        .iter()
        .rposition(|r| r["role"] != "tool")
        .map_or(0, |i| i + 1)
        .min(protect_from);
    for row in &mut rows[..end] {
        if row["role"] == "assistant" {
            for call in row["tool_calls"].as_array().into_iter().flatten() {
                if let Some(id) = call["id"].as_str() {
                    calls.insert(id.to_owned(), call["function"].clone());
                }
            }
        }
        if row["role"] != "tool" {
            continue;
        }
        let Some(text) = row["content"].as_str() else {
            continue;
        };
        let len = text.chars().count();
        if len <= PRUNE_MIN_CHARS
            || (len < 400
                && text.starts_with('[')
                && (text.contains(" chars)") || text.contains(" chars result)")))
            || is_outcome_stub(text)
            || text.starts_with("[Duplicate tool output")
            || text.starts_with("[screenshot removed")
            || text.starts_with(SKILL_PRUNED_MARKER_PREFIX)
        {
            continue;
        }
        let Some(call) = row["tool_call_id"].as_str().and_then(|id| calls.get(id)) else {
            continue;
        };
        let Some(name) = call["name"].as_str() else {
            continue;
        };
        let args = call["arguments"]
            .as_str()
            .map(payload)
            .unwrap_or_else(|| call["arguments"].clone());
        if name == "skill_view"
            && protected_skills
                .iter()
                .any(|s| s.eq_ignore_ascii_case(args["name"].as_str().unwrap_or("")))
        {
            continue;
        }
        let stub = summarize_tool_result(name, &args, text, row["disposition"].as_str());
        if stub.chars().count() < len {
            row["content"] = Value::String(stub);
            changed += 1;
        }
    }
    changed
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RouteOffloadVerdict {
        action: String,
        messages: serde_json::Value,
    }
}

crate::native::inputs::fields! {
    Args {
        content,
        operations,
        path => ".",
        ref_field ["ref"] => "",
        target => "content",
        tasks,
        url => "",
        urls => [],
    }
    Body {
        executed,
        exit_code,
        output,
        status,
    }
    Msg {
        effect_disposition,
        role,
        tool_call_id => "",
    }
    Payload {
        code,
        completion_reason,
        count,
        error,
        exit_code,
        job,
        outcome_uncertain,
        responses,
        status,
        success,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        status,
        user_response,
    }
    Job {
        execution_error,
        execution_skipped,
        execution_success,
    }
    Result {
        total_count,
        total_count_is_lower_bound,
        truncated,
    }
    Row {
        content,
        role,
    }
}

pub const COLD_CACHE_MIN_RECLAIM_TOKENS: usize = 16_000;
pub const UNREAD_STUB_EXCERPT_CHARS: usize = 600;
pub const MAX_PRUNED_SKILL_MARKERS: usize = 20;

crate::native::inputs::required! {
    Body {
        status,
        tool,
    }
    Original {
        content,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        status ["status"],
        user_response ["user_response"],
    }
    Payload {
        user_response ["user_response"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    First {
        url_or_href ["url", "href"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    First {
        href,
        url,
    }
    Original {
        effect_disposition,
        tool_call_id => "",
    }
}

crate::native::inputs::assign! {
    Replacement {
        set_db_row_snapshot ["_db_row_snapshot"],
    }
}

crate::native::inputs::checks! {
    Body {
        executed_is_false ["executed"] eq => false,
        output_is_empty_string ["output"] eq => "",
    }
    Entry {
        status_is_answered ["status"] eq => "answered",
    }
    Job {
        execution_success_is_false ["execution_success"] eq => false,
    }
    Msg {
        role_is_tool ["role"] eq => "tool",
    }
    Payload {
        code_is_human_has_control ["code"] eq => "human_has_control",
        completion_reason_is_not_killed ["completion_reason"] ne => "killed",
        outcome_uncertain_is_true ["outcome_uncertain"] eq => true,
        status_is_interrupted ["status"] eq => "interrupted",
        status_is_timeout ["status"] eq => "timeout",
        success_is_not_false ["success"] ne => false,
    }
    Result {
        total_count_is_lower_bound_is_true ["total_count_is_lower_bound"] eq => true,
    }
    Row {
        role_is_tool ["role"] eq => "tool",
    }
}
