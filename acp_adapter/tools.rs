//! ACP tool-call display projection. Callers supply only viewer-authorized data.
use serde_json::{json, Value};
pub fn get_tool_kind(name: &str) -> &'static str {
    match name {
        "read_file" | "skill_view" | "skills_list" | "browser_snapshot" | "browser_vision"
        | "browser_get_images" | "vision_analyze" => "read",
        "write_file" | "patch" | "skill_manage" => "edit",
        "search_files" => "search",
        "terminal" | "process" | "execute_code" | "browser_click" | "browser_type"
        | "browser_scroll" | "browser_press" | "browser_back" | "delegate_task"
        | "image_generate" | "text_to_speech" => "execute",
        "web_search" | "web_extract" | "browser_navigate" => "fetch",
        "_thinking" => "think",
        _ => "other",
    }
}
pub fn coerce_tool_args(raw: &Value) -> Value {
    let args = match raw {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({"raw":s})),
        _ => raw.clone(),
    };
    if args.is_object() {
        args
    } else {
        json!({})
    }
}
pub fn json_loads_maybe(s: &str) -> Option<Value> {
    serde_json::Deserializer::from_str(s.trim())
        .into_iter::<Value>()
        .next()?
        .ok()
}
pub fn truncate_text(s: &str, n: usize) -> String {
    let mut iter = s.chars();
    let mut out: String = iter.by_ref().take(n).collect();
    if iter.next().is_some() {
        out.push('…');
    }
    out
}
pub fn tool_result_failed(result: &str, name: &str) -> bool {
    if result.starts_with("Error executing tool '") {
        return true;
    }
    let Some(v) = json_loads_maybe(result) else {
        return false;
    };
    v["success"] == false
        || v["ok"] == false
        || v.get("exit_code")
            .or_else(|| v.get("returncode"))
            .and_then(Value::as_i64)
            .is_some_and(|n| n != 0)
        || ((get_tool_kind(name) != "other"
            || matches!(name, "todo" | "memory" | "session_search" | "cronjob"))
            && !v["error"].is_null()
            && v["error"] != false
            && v["error"] != ""
            && (v["content"].is_null() || v["content"] == ""))
}
fn text(s: &str) -> Value {
    json!({"type":"content","content":{"type":"text","text":s}})
}
pub fn build_tool_title(name: &str, args: &Value) -> String {
    let preview = [
        "path",
        "query",
        "pattern",
        "name",
        "action",
        "target",
        "task",
        "goal",
        "session_id",
    ]
    .iter()
    .find_map(|k| args[*k].as_str().map(str::trim).filter(|s| !s.is_empty()));
    match preview {
        Some(s) => format!("{name}: {}", truncate_text(s, 80)),
        None => name.to_string(),
    }
}
pub fn extract_locations(args: &Value) -> Vec<Value> {
    let Some(path) = args["path"].as_str().filter(|p| !p.is_empty()) else {
        return vec![];
    };
    let mut item = json!({"path":path});
    if let Some(n) = args["offset"]
        .as_u64()
        .filter(|n| *n != 0)
        .or_else(|| args["line"].as_u64())
    {
        item["line"] = n.into();
    }
    vec![item]
}
pub fn build_tool_start(id: &str, name: &str, args: &Value) -> Value {
    let args = coerce_tool_args(args);
    let mut out = json!({"sessionUpdate":"tool_call","toolCallId":id,"title":build_tool_title(name,&args),
        "kind":get_tool_kind(name),"status":"in_progress","locations":extract_locations(&args)});
    let mut summary = json!({});
    for k in [
        "action",
        "path",
        "offset",
        "limit",
        "query",
        "pattern",
        "name",
        "mode",
        "target",
        "session_id",
    ] {
        let v = &args[k];
        if v.is_string() || v.is_number() || v.is_boolean() {
            summary[k] = v.clone();
        }
    }
    if summary != json!({}) {
        out["content"] = json!([text(&truncate_text(&summary.to_string(), 1200))]);
    }
    out
}
pub fn parse_unified_diff_content(input: &str) -> Vec<Value> {
    let mut results = vec![];
    let mut path = "";
    let mut old = vec![];
    let mut new = vec![];
    for line in input.lines().chain(std::iter::once("--- ")) {
        if let Some(s) = line.strip_prefix("--- ") {
            if !path.is_empty() && path != "/dev/null" {
                let name = path
                    .strip_prefix("a/")
                    .or_else(|| path.strip_prefix("b/"))
                    .unwrap_or(path);
                results.push(json!({"type":"diff","path":name,"oldText":(!old.is_empty()).then(||old.join("\n")),"newText":new.join("\n")}));
            }
            old.clear();
            new.clear();
            path = s.trim();
        } else if let Some(s) = line.strip_prefix("+++ ") {
            if s.trim() != "/dev/null" {
                path = s.trim();
            }
        } else if let Some(s) = line.strip_prefix('+') {
            new.push(s);
        } else if let Some(s) = line.strip_prefix('-') {
            old.push(s);
        } else if let Some(s) = line.strip_prefix(' ') {
            new.push(s);
            old.push(s);
        }
    }
    results
}
pub fn build_tool_complete(
    id: &str,
    name: &str,
    result: Option<&str>,
    args: Option<&Value>,
    is_error: bool,
) -> Value {
    let raw = result.unwrap_or("");
    let failed = is_error || tool_result_failed(raw, name);
    let mut out = json!({"sessionUpdate":"tool_call_update","toolCallId":id,"kind":get_tool_kind(name),
        "status":if failed{"failed"}else{"completed"}});
    if name == "web_extract" && !failed {
        return out;
    }
    let v = json_loads_maybe(raw).unwrap_or(Value::Null);
    let mut content = vec![];
    if get_tool_kind(name) == "edit" {
        if let Some(diff) = v["diff"].as_str().or_else(|| v["patch"].as_str()) {
            content = parse_unified_diff_content(diff);
        }
        if content.is_empty() && !failed {
            if let Some(a) = args {
                if let (Some(path), Some(new)) = (
                    a["path"].as_str(),
                    a["new_text"].as_str().or_else(|| a["content"].as_str()),
                ) {
                    content.push(
                        json!({"type":"diff","path":path,"oldText":a["old_text"],"newText":new}),
                    );
                }
            }
        }
    }
    if content.is_empty() && !raw.trim().is_empty() {
        let fields: &[&str] = if failed {
            &["error", "message", "stderr"]
        } else {
            &[
                "output", "content", "stdout", "message", "summary", "result",
            ]
        };
        let body = fields.iter().find_map(|k| v[*k].as_str()).unwrap_or(raw);
        content.push(text(&truncate_text(body, 5000)));
    }
    if !content.is_empty() {
        out["content"] = Value::Array(content);
    }
    out
}
pub fn build_tool_abandoned(id: &str, name: &str) -> Value {
    build_tool_complete(
        id,
        name,
        Some("This tool call ended without a result (blocked, denied, or interrupted)."),
        None,
        true,
    )
}

pub fn matches_polished_tools(value: &str) -> bool {
    matches!(
        value,
        "todo"
            | "memory"
            | "session_search"
            | "delegate_task"
            | "read_file"
            | "write_file"
            | "patch"
            | "search_files"
            | "terminal"
            | "process"
            | "execute_code"
            | "skill_view"
            | "skills_list"
            | "skill_manage"
            | "web_search"
            | "web_extract"
            | "browser_navigate"
            | "browser_click"
            | "browser_type"
            | "browser_press"
            | "browser_scroll"
            | "browser_back"
            | "browser_snapshot"
            | "browser_console"
            | "browser_get_images"
            | "browser_vision"
            | "vision_analyze"
            | "image_generate"
            | "text_to_speech"
            | "cronjob"
            | "send_message"
            | "clarify"
            | "discord"
            | "discord_admin"
            | "kanban_create"
            | "kanban_show"
            | "kanban_comment"
            | "kanban_complete"
            | "kanban_block"
            | "kanban_request_review"
            | "kanban_request_changes"
            | "kanban_link"
            | "kanban_heartbeat"
    )
}

pub const ORDERED_PRIORITY_KEYS: &[&str] = &[
    "message",
    "status",
    "id",
    "task_id",
    "issue_id",
    "title",
    "name",
    "entity_id",
    "state",
    "service",
    "url",
    "path",
    "file_path",
    "count",
    "total",
    "next_run",
];

crate::native::inputs::fields! {
    Args {
        content || "",
        file_content || "",
        new_string || "",
        old_string || "",
        session_id || "",
        target || "memory",
        tasks,
        todos,
    }
    Arguments {
        line,
        offset,
        path,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        description || "",
        entry_count,
        exit_code,
        file,
        file_path || "SKILL.md",
        files,
        files_modified,
        images,
        linked_files,
        matches,
        mode || "search",
        name || "skill",
        output || "",
        processes,
        query,
        replacement_count,
        replacements,
        results,
        returncode,
        session_id,
        state,
        status,
        stdout_truncated,
        success,
        summary,
        target,
        todos,
        total_duration_seconds,
        total_lines,
        truncated,
        url,
        usage,
        warning || "",
        web,
    }
    Item {
        child_role ["_child_role"],
        content,
        description || "",
        duration_seconds,
        error || "",
        id || "",
        message_count,
        model,
        parent || "",
        preview || "",
        session_id,
        source || "",
        summary,
        task_index,
        title,
        tool_trace,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Summary {
        cancelled => 0,
        completed => 0,
        in_progress => 0,
        pending => 0,
    }
}

crate::native::inputs::required! {
    Data {
        todos,
    }
    Item {
        duration_seconds,
        model,
    }
    State {
        new_field ["new"],
        new_lines,
        old,
        old_lines,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Arguments {
        offset_or_line ["offset", "line"],
    }
    Data {
        file_or_path ["file", "path"],
        images_or_data ["images", "data"],
        message_or_error ["message", "error"],
        replacements_or_replacement_count ["replacements", "replacement_count"],
        status_or_state ["status", "state"],
    }
    Img {
        url_or_src ["url", "src"],
    }
    Item {
        content_or_id ["content", "id"],
        summary_or_preview ["summary", "preview"],
        title_or_url ["title", "url"],
    }
    Match {
        content_or_text ["content", "text"],
        line_or_line_number ["line", "line_number"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Img {
        alt || "",
        src || "",
        url,
    }
    Match {
        content,
        line,
        line_number,
        text || "",
    }
    Proc {
        command || "",
        exited,
        status,
    }
}

crate::native::inputs::assign! {
    State {
        set_new ["new"],
        set_old ["old"],
    }
}

crate::native::inputs::checks! {
    Data {
        entry_count_is_not_null ["entry_count"] ne => null,
        has_content ["content"] truthy,
        has_error ["error"] truthy,
        has_message ["message"] truthy,
        has_stdout_truncated ["stdout_truncated"] truthy,
        has_url ["url"] truthy,
        has_usage ["usage"] truthy,
        success_is_false ["success"] eq => false,
    }
}

crate::native::inputs::normalized! {
    Args {
        session_id_strip ["session_id"] trim false true => "",
    }
    Data {
        description_strip ["description"] trim true true => "",
        error_strip ["error"] trim false true => "",
        file_path_strip ["file_path"] trim false true => "SKILL.md",
        message_strip ["message"] trim true true => "",
        name_strip ["name"] trim false true => "skill",
        warning_strip ["warning"] trim true true => "",
    }
    Img {
        alt_strip ["alt"] trim true true => "",
        src_strip ["src"] trim false true => "",
    }
    Item {
        description_strip ["description"] trim true true => "",
        error_strip ["error"] trim true true => "",
        id_strip ["id"] trim false true => "",
        preview_strip ["preview"] trim false true => "",
        source_strip ["source"] trim true true => "",
    }
    Match {
        text_strip ["text"] trim false true => "",
    }
    Proc {
        command_strip ["command"] trim true true => "",
    }
}
