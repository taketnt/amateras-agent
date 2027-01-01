//! Convert images on the outgoing copy only. Descriptions are supplied by
//! the host, never fetched from a URL or a path in conversation history.
use super::image_routing::{capability_flag, decide_image_input_mode, ImageMode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const MAX_INLINE: usize = 20 * 1024 * 1024;
const TOOL_REMOVED: &str =
    "[image content removed — provider does not accept list-type tool message content]";

fn image(part: &Value) -> bool {
    matches!(
        part["type"].as_str(),
        Some("image_url" | "input_image" | "image")
    )
}
fn source(part: &Value) -> &str {
    [
        &part["image_url"]["url"],
        &part["image_url"],
        &part["source"]["url"],
        &part["file_id"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find(|s| !s.is_empty())
    .unwrap_or_default()
}
fn text_parts(parts: &[Value], any: bool) -> Vec<&str> {
    parts
        .iter()
        .filter_map(|p| {
            p.as_str().or_else(|| {
                if any || matches!(p["type"].as_str(), Some("text" | "input_text")) {
                    p["text"].as_str()
                } else {
                    None
                }
            })
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
pub fn description_key(url: &str) -> String {
    format!("{:x}", Sha256::digest(url.as_bytes()))
}

fn image_note(part: &Value, role: &str, cache: &Value) -> String {
    let url = source(part);
    let label = match role {
        "tool" => "tool result",
        "assistant" => "assistant",
        _ => "user",
    };
    if url.is_empty() {
        return "[An image was attached but no image source was available.]".into();
    }
    if url.starts_with("data:")
        && url
            .split_once(',')
            .is_some_and(|(_, data)| data.len() > MAX_INLINE)
    {
        return format!("[The {label} attached an image, but it is over the 15 MiB limit for describing inline images, so it was not described. It was not rejected as corrupt; if its contents matter, ask for a smaller copy.]");
    }
    if let Some(description) = cache
        .as_object()
        .and_then(|map| map.get(&description_key(url)))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("[The {label} attached an image. Here's what it contains:\n{description}]");
    }
    format!("[The {label} attached an image. No local image description is available.]")
}

fn replace_content(row: &mut Value, content: Value) {
    row["content"] = content;
    if let Some(map) = row.as_object_mut() {
        for key in [
            "api_content",
            "_db_persisted",
            "_db_row_snapshot",
            "codex_message_items",
            "anthropic_content_blocks",
            "bedrock_content_blocks",
        ] {
            map.remove(key);
        }
    }
}

fn tool_text(parts: &[Value]) -> String {
    let text = text_parts(parts, false).join("\n\n");
    if text.is_empty() {
        TOOL_REMOVED.into()
    } else {
        text
    }
}
fn route_key(options: &Value) -> (String, String) {
    (
        options["provider"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase(),
        options["model"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned(),
    )
}

/// Per-session knowledge about providers that reject lists in tool results.
#[derive(Default)]
pub struct VisionMessagePrep {
    rejected: HashSet<(String, String)>,
}
impl VisionMessagePrep {
    /// Size-only failures must not disable native images for later requests.
    pub fn strip_tool_images(
        &mut self,
        rows: &mut [Value],
        options: &Value,
        remember_model: bool,
        mut reset_dedup: impl FnMut(),
    ) -> bool {
        let key = route_key(options);
        if remember_model && !key.1.is_empty() {
            self.rejected.insert(key);
        }
        let mut changed = false;
        for row in rows {
            if row["role"] != "tool" {
                continue;
            }
            if let Some(parts) = row["content"].as_array().filter(|a| a.iter().any(image)) {
                let text = tool_text(parts);
                replace_content(row, text.into());
                changed = true;
            }
        }
        if changed {
            reset_dedup();
        }
        changed
    }
    fn accepts_tool_images(&self, options: &Value) -> bool {
        capability_flag(&options["supports_vision_tool_messages"])
            .or_else(|| capability_flag(&options["profile"]["supports_vision_tool_messages"]))
            != Some(false)
            && !self.rejected.contains(&route_key(options))
    }

    pub fn tool_result_content(
        &self,
        name: &str,
        result: &Value,
        options: &Value,
        mut reset_dedup: impl FnMut(),
    ) -> Value {
        let Some(parts) = result["content"]
            .as_array()
            .filter(|_| result["_multimodal"] == true)
        else {
            return result.clone();
        };
        let native = decide_image_input_mode(options) == ImageMode::Native;
        if !parts.iter().any(image) || native && self.accepts_tool_images(options) {
            return result["content"].clone();
        }
        let summary = result["text_summary"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| {
                let texts: Vec<_> = parts
                    .iter()
                    .filter(|p| p["type"] == "text")
                    .filter_map(|p| p["text"].as_str())
                    .collect();
                if texts.is_empty() {
                    "[multimodal tool result]".to_owned()
                } else {
                    texts.join("\n")
                }
            });
        if name == "computer_use" {
            reset_dedup();
            if !native {
                return Value::String(json!({"error":"computer_use returned screenshot/image content, but the active model/provider does not support image input. Switch to a vision-capable model for desktop computer use, or use browser tools for browser tasks.","text_summary":summary}).to_string());
            }
        }
        Value::String(summary)
    }

    pub fn prepare_messages(&self, rows: &mut [Value], options: &Value) {
        let native = decide_image_input_mode(options) == ImageMode::Native;
        let tool_images = self.accepts_tool_images(options);
        for row in rows {
            let role = row["role"].as_str().unwrap_or("user");
            let content = &row["content"];
            if role == "tool" && content["_multimodal"] == true && content["content"].is_array() {
                let result = self.tool_result_content(
                    row["name"].as_str().unwrap_or_default(),
                    content,
                    options,
                    || {},
                );
                replace_content(row, result);
                continue;
            }
            let Some(parts) = content.as_array().filter(|a| a.iter().any(image)) else {
                continue;
            };
            let text = if native {
                if role != "tool" || tool_images {
                    continue;
                }
                tool_text(parts)
            } else {
                let mut notes: Vec<_> = parts
                    .iter()
                    .filter(|part| image(part))
                    .map(|part| image_note(part, role, &options["image_descriptions"]))
                    .collect();
                let rest = text_parts(parts, true).join("\n");
                if !rest.is_empty() {
                    notes.push(rest);
                }
                notes.join("\n\n")
            };
            replace_content(row, text.into());
        }
    }
}

pub fn lookup_data_url_suffixes(key: &str) -> Option<&'static str> {
    match key {
        "image/png" => Some(".png"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        "image/jpeg" | "image/jpg" => Some(".jpg"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Msg {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        image_url => {},
        text => "",
        type_field ["type"],
    }
    Result {
        analysis || "",
        content || [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ImageData {
        url => "",
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Host {
        dashscope ["dashscope"],
        minimax ["minimax"],
    }
}

crate::native::inputs::assign! {
    Msg {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_not_tool ["role"] ne => "tool",
    }
}

crate::native::inputs::normalized! {
    Result {
        analysis_strip ["analysis"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image_row(role: &str) -> Value {
        json!({"role":role,"content":[{"type":"image_url","image_url":{"url":"private"}},{"type":"input_text","text":" kept "},"second",{"type":"unknown","text":"other"}]})
    }
    fn vision() -> Value {
        json!({"provider":" Custom ","model":"vision","supports_vision":true})
    }
    #[test]
    fn descriptions_follow_source_order_without_urls() {
        let mut rows = [image_row("assistant")];
        rows[0]["content"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"input_image","image_url":"second-url"}));
        let mut options = json!({"image_descriptions":{}});
        options["image_descriptions"][description_key("private")] = json!("diagram");
        options["image_descriptions"][description_key("second-url")] = json!(" chart ");
        VisionMessagePrep::default().prepare_messages(&mut rows, &options);
        assert_eq!(rows[0]["content"],"[The assistant attached an image. Here's what it contains:\ndiagram]\n\n[The assistant attached an image. Here's what it contains:\nchart]\n\nkept\nsecond\nother");
    }
    #[test]
    fn absent_source_and_image_only_rows_stay_visible() {
        let mut rows = [
            json!({"role":"user","content":[{"type":"input_image"}]}),
            json!({"role":"user","content":[{"type":"image_url","image_url":"private"}]}),
        ];
        VisionMessagePrep::default().prepare_messages(&mut rows, &Value::Null);
        assert_eq!(
            rows[0]["content"],
            "[An image was attached but no image source was available.]"
        );
        assert!(rows[1]["content"]
            .as_str()
            .unwrap()
            .contains("No local image description"));
        assert!(!rows[1].to_string().contains("private"));
    }
    #[test]
    fn native_route_can_reject_tool_images_only() {
        let mut rows = [image_row("user"), image_row("tool")];
        let mut options = vision();
        options["profile"] = json!({"supports_vision_tool_messages":false});
        VisionMessagePrep::default().prepare_messages(&mut rows, &options);
        assert_eq!(rows[0], image_row("user"));
        assert_eq!(rows[1]["content"], "kept\n\nsecond");
    }
    #[test]
    fn tool_rejection_scoped_to_provider_and_exact_model() {
        let mut prep = VisionMessagePrep::default();
        let mut rows = [image_row("user"), image_row("tool"), image_row("tool")];
        let mut resets = 0;
        assert!(prep.strip_tool_images(&mut rows, &vision(), true, || resets += 1));
        assert_eq!(resets, 1);
        assert_eq!(rows[0], image_row("user"));
        assert!(!prep.strip_tool_images(&mut rows, &vision(), true, || panic!()));
        let mut opts = vision();
        opts["provider"] = json!("custom");
        let mut same = [image_row("tool")];
        prep.prepare_messages(&mut same, &opts);
        assert!(same[0]["content"].is_string());
        for (k, v) in [("model", "Vision"), ("provider", "other")] {
            let mut other = opts.clone();
            other[k] = json!(v);
            let mut rows = [image_row("tool")];
            prep.prepare_messages(&mut rows, &other);
            assert_eq!(rows[0], image_row("tool"));
        }
    }
    #[test]
    fn size_failure_does_not_disable_images() {
        let mut prep = VisionMessagePrep::default();
        let mut rows =
            [json!({"role":"tool","content":[{"type":"image_url","image_url":"private"}]})];
        assert!(prep.strip_tool_images(&mut rows, &vision(), false, || {}));
        assert_eq!(rows[0]["content"], TOOL_REMOVED);
        let mut next = [image_row("tool")];
        prep.prepare_messages(&mut next, &vision());
        assert_eq!(next[0], image_row("tool"));
    }
    #[test]
    fn computer_use_reports_missing_capability_and_resets_dedup() {
        let prep = VisionMessagePrep::default();
        let tool = json!({"_multimodal":true,"text_summary":"summary","content":image_row("tool")["content"]});
        let mut resets = 0;
        let r = prep.tool_result_content("computer_use", &tool, &Value::Null, || resets += 1);
        let error: Value = serde_json::from_str(r.as_str().unwrap()).unwrap();
        assert_eq!(error["text_summary"], "summary");
        assert!(error["error"].as_str().unwrap().contains("vision-capable"));
        assert_eq!(resets, 1);
        assert_eq!(
            prep.tool_result_content("browser", &tool, &Value::Null, || panic!()),
            "summary"
        );
        assert_eq!(
            prep.tool_result_content("computer_use", &tool, &vision(), || panic!()),
            tool["content"]
        );
    }
    #[test]
    fn no_image_leaves_arrays_and_non_envelopes_alone() {
        let prep = VisionMessagePrep::default();
        let row = json!({"role":"tool","content":[{"type":"text","text":"hello"}]});
        let mut rows = [row.clone()];
        prep.prepare_messages(&mut rows, &Value::Null);
        assert_eq!(rows[0], row);
        assert_eq!(
            prep.tool_result_content("computer_use", &row, &Value::Null, || panic!()),
            row
        );
    }
}
