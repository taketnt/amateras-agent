//! Validate text input, response IDs and completed output without invoking transport.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub fn is_persistent_reasoning_request(req: &Value) -> bool {
    req["reasoning"]["experimental"]["persistent"].is_object()
}
pub fn downgrade_persistent_reasoning_for_toolless_request(req: &mut Value, effort: &str) -> bool {
    if !is_persistent_reasoning_request(req) {
        return false;
    }
    if let Some(reasoning) = req["reasoning"].as_object_mut() {
        reasoning.remove("experimental");
        reasoning.insert("effort".into(), json!(effort));
        return true;
    }
    false
}
pub fn clamp_responses_call_id(call_id: &str) -> String {
    if call_id.chars().count() <= 64 {
        return call_id.to_owned();
    }
    format!(
        "call_{}",
        &format!("{:x}", Sha256::digest(call_id.as_bytes()))[..32]
    )
}
pub fn split_responses_tool_id(raw: &str) -> (Option<&str>, Option<&str>) {
    fn present(s: &str) -> Option<&str> {
        let s = s.trim();
        (!s.is_empty()).then_some(s)
    }
    let raw = raw.trim();
    if let Some((call, item)) = raw.split_once('|') {
        return (present(call), present(item));
    }
    if raw.starts_with("fc_") {
        (None, present(raw))
    } else {
        (present(raw), None)
    }
}
pub fn derive_responses_function_call_id(call: &str, item: Option<&str>) -> Option<String> {
    if let Some(s) = item
        .map(str::trim)
        .filter(|s| s.starts_with("fc_") && s.len() <= 64)
    {
        return Some(s.into());
    }
    let clean: String = call
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '_' | '-'))
        .collect();
    if clean.is_empty() {
        return None;
    }
    let stem = clean
        .strip_prefix("fc_")
        .or_else(|| clean.strip_prefix("call_"))
        .unwrap_or(&clean);
    if stem.is_empty() {
        return None;
    }
    Some(format!("fc_{}", &stem[..stem.len().min(48)]))
}
pub fn neutralize_harmony_tokens(text: &str) -> String {
    if !text.contains('<') || !text.contains('|') {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find('>') else { break };
        let visible:String=rest[..=end].chars().filter(|c|!matches!(*c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')).collect();
        if matches!(
            visible.as_str(),
            "<|start|>"
                | "<|end|>"
                | "<|channel|>"
                | "<|message|>"
                | "<|constrain|>"
                | "<|return|>"
                | "<|call|>"
        ) {
            out.push_str(&visible.replace('|', "｜"));
            rest = &rest[end + 1..];
        } else {
            out.push('<');
            rest = &rest[1..]
        }
    }
    out.push_str(rest);
    out
}
pub fn cli_text_input(text: &str) -> Result<Value, &'static str> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err("invalid text input");
    }
    Ok(json!([{"type":"text","text":neutralize_harmony_tokens(text)}]))
}
pub fn completed_message_text(item: &Value) -> Option<String> {
    if item.get("status").is_some_and(|s| s != "completed") {
        return None;
    }
    match item["type"].as_str()? {
        "agentMessage" => item["text"].as_str().map(String::from),
        "message" if item["role"] == "assistant" => {
            let body: String = item["content"]
                .as_array()?
                .iter()
                .filter(|p| matches!(p["type"].as_str(), Some("output_text" | "text")))
                .filter_map(|p| p["text"].as_str())
                .collect();
            (!body.is_empty()).then_some(body)
        }
        _ => None,
    }
}

crate::native::records::snapshot! {
    pub struct ResponsesEndpointQuirks {
        replay_item_ids: bool => true,
        prompt_cache_key: bool => true,
        issuer_kind: String => "",
        native_compaction: bool => true,
        profile_reasoning: bool => false,
    }
}

crate::native::records::snapshot! {
    pub struct ReplayItem {
        position: f64,
        wire: std::collections::BTreeMap<String, serde_json::Value>,
    }
}

crate::native::records::snapshot! {
    pub struct NativeReplayRoute {
        is_xai_responses: bool,
        drop_replay_item_ids: bool,
        replay_encrypted_reasoning: bool,
        current_issuer_kind: String,
        current_issuer_model: Option<String>,
    }
}

crate::native::failure::named! {
    CodexUnsupportedVideoError: ["ValueError", "Exception"],
}

pub fn matches_role_message_phases(value: &str) -> bool {
    matches!(value, "commentary" | "final_answer")
}

pub fn lookup_audio_role_omissions(key: &str) -> Option<&'static str> {
    match key {
        "assistant" => Some("only user messages can carry audio"),
        "tool" => Some("this endpoint takes audio only in user messages"),
        _ => None,
    }
}

pub fn matches_responses_builtin_tool_types(value: &str) -> bool {
    matches!(
        value,
        "web_search"
            | "web_search_preview"
            | "file_search"
            | "code_interpreter"
            | "image_generation"
            | "computer_use_preview"
            | "local_shell"
            | "clock"
    )
}

pub fn matches_video_part_types(value: &str) -> bool {
    matches!(value, "video" | "video_url" | "input_video")
}

pub fn matches_response_message_statuses(value: &str) -> bool {
    matches!(value, "completed" | "incomplete" | "in_progress")
}

pub fn matches_text_part_types(value: &str) -> bool {
    matches!(value, "text" | "input_text" | "output_text")
}

pub fn matches_image_part_types(value: &str) -> bool {
    matches!(value, "image_url" | "input_image")
}

pub fn matches_audio_part_types(value: &str) -> bool {
    matches!(value, "audio" | "input_audio")
}

pub const ORDERED_OPENAI_ALL_TURNS_FAMILIES: &[&str] = &["gpt-5.4", "gpt-5.5", "gpt-5.6", "gpt-6"];

pub fn matches_server_side_tool_call_types(value: &str) -> bool {
    matches!(
        value,
        "web_search_call"
            | "file_search_call"
            | "code_interpreter_call"
            | "image_generation_call"
            | "computer_call"
            | "local_shell_call"
            | "mcp_call"
            | "clock_call"
    )
}

pub fn lookup_audio_media_types(key: &str) -> Option<&'static str> {
    match key {
        "wav" | "x-wav" | "wave" | "vnd.wave" => Some("audio/wav"),
        "mp3" | "mpeg" => Some("audio/mpeg"),
        "m4a" | "x-m4a" | "mp4" => Some("audio/mp4"),
        "webm" => Some("audio/webm"),
        "ogg" => Some("audio/ogg"),
        _ => None,
    }
}

pub fn matches_client_video_call_types(value: &str) -> bool {
    matches!(value, "video_metadata_call" | "video_read_call")
}

pub fn matches_incomplete_statuses(value: &str) -> bool {
    matches!(value, "queued" | "in_progress" | "incomplete")
}

crate::native::patterns::compiled!(
    TOOL_CALL_LEAK_PATTERN,
    r#"(?i)(?:^|[\s>|])to=functions\.[A-Za-z_][\w.]*"#
);

crate::native::patterns::compiled!(
    SHELL_JSON_LEAK_PATTERN,
    r#"(?:^|\n)\s*\{\s*"cmd"\s*:\s*"(?:\\.|[^"\\])*"(?:\s*,\s*"[A-Za-z_][\w-]*"\s*:\s*(?:"(?:\\.|[^"\\])*"|true|false|null|-?\d+(?:\.\d+)?))*\s*\}\s*$"#
);

crate::native::patterns::compiled!(
    HARMONY_CONTROL_TOKEN_PATTERN,
    r#"<\|(start|end|channel|message|constrain|return|call)\|>"#
);

crate::native::patterns::compiled!(BASE64_PATTERN, r#"\A(?:[A-Za-z0-9+/]*={0,2})\z"#);

crate::native::patterns::compiled!(
    DEVELOPER_INSTRUCTIONS_MODEL_PATTERN,
    r#"(?:^|[/:.])gpt-(?:6\.(?:[2-9]|[1-9]\d+)|[7-9]|[1-9]\d+)(?:[-.]|$)"#
);

crate::native::inputs::fields! {
    ApiKwargs {
        input,
        instructions,
        reasoning,
        store => false,
        stream,
        tools,
    }
    Kwargs {
        input,
        instructions,
    }
    Msg {
        codex_message_items,
        codex_reasoning_items,
        codex_reasoning_trimmed,
        phase,
        role,
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        call_id,
        function => {},
        id,
        issuer_kind ["_issuer_kind"],
        issuer_model ["_issuer_model"],
        name,
        output => "",
        phase,
        role,
        summary,
        type_field ["type"],
    }
    Part {
        detail,
        image_url,
        video_id || "",
    }
    Tool {
        description => "",
        name,
        parameters,
        strict => false,
        type_field ["type"],
    }
}

pub const MAX_INLINE_AUDIO_URL_CHARS: usize = 50 * 1024 * 1024;
pub const MAX_RESPONSES_ITEM_ID_LENGTH: usize = 64;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        codex_output_index ["_codex_output_index"],
        id,
        phase,
        status,
    }
    RawItem {
        content,
        id,
        role,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    ApiKwargs {
        reasoning,
    }
    Item {
        type_field ["type"],
    }
    Msg {
        codex_message_items,
    }
    Normalized {
        tools,
    }
    Part {
        text,
    }
    Ri {
        type_field ["type"],
    }
    Route {
        endpoint,
        is_xai_responses,
    }
    Val {
        data,
    }
    VideoItem {
        type_field ["type"],
    }
    Wire {
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ApiKwargs {
        stream ["stream"],
    }
    Msg {
        api_content ["api_content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Experimental {
        persistent,
    }
    Fn {
        name,
    }
    Item {
        encrypted_content,
    }
    Normalized {
        tools,
    }
    Reasoning {
        experimental,
    }
    Ri {
        encrypted_content,
        id,
        issuer_kind ["_issuer_kind"],
        issuer_model ["_issuer_model"],
        type_field ["type"],
    }
    Tc {
        call_id,
        function => {},
        id,
    }
    Url {
        url,
    }
    Val {
        data,
        format || "",
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_instructions remove ["instructions"] => null,
    }
    Msg {
        pop_codex_reasoning_items remove ["codex_reasoning_items"],
    }
}

crate::native::inputs::assign! {
    ApiKwargs {
        set_reasoning ["reasoning"],
    }
    ImagePart {
        set_detail ["detail"],
    }
    Item {
        set_phase ["phase"],
    }
    Kwargs {
        set_input ["input"],
    }
    Msg {
        set_codex_reasoning_items ["codex_reasoning_items"],
    }
    Normalized {
        set_extra_body ["extra_body"],
        set_input ["input"],
        set_instructions ["instructions"],
        set_store ["store"] => false,
        set_stream ["stream"] => true,
        set_tools ["tools"],
    }
    Raw {
        set_codex_output_index ["_codex_output_index"],
    }
    RawItem {
        set_codex_output_index ["_codex_output_index"],
        set_id ["id"],
        set_issuer_kind ["_issuer_kind"],
        set_issuer_model ["_issuer_model"],
        set_summary ["summary"],
    }
    Reasoning {
        set_effort ["effort"],
    }
}

crate::native::inputs::checks! {
    Item {
        role_is_assistant ["role"] eq => "assistant",
        role_is_developer ["role"] eq => "developer",
        role_is_not_developer ["role"] ne => "developer",
        type_is_compaction ["type"] eq => "compaction",
    }
    Msg {
        has_codex_message_items ["codex_message_items"] truthy,
        has_codex_reasoning_trimmed ["codex_reasoning_trimmed"] truthy,
    }
    RawItem {
        role_is_assistant ["role"] eq => "assistant",
        type_is_message ["type"] eq => "message",
    }
    Ri {
        type_is_compaction ["type"] eq => "compaction",
    }
}

crate::native::inputs::normalized! {
    ApiKwargs {
        instructions_strip ["instructions"] trim false false,
        model_lower ["model"] lower true true => "",
    }
    Part {
        type_field_strip ["type"] trim true true => "",
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
    Val {
        format_strip_lower ["format"] trim_lower true true => "",
    }
}
