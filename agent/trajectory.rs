//! Produce one ShareGPT record at a time. The host owns the clock, the
//! application-specific redactor, and any locking needed by the destination.
use super::{
    api_request_hooks::is_sensitive_hook_key,
    redaction::{field_dumps::secret_key, prefix_matcher::mask_prefixes},
};
use serde_json::{json, Value};

pub type Redactor<'a> = dyn Fn(&str) -> Result<String, String> + 'a;

pub fn convert_scratchpad_to_think(content: &str) -> String {
    if !content.contains("<REASONING_SCRATCHPAD>") {
        return content.into();
    }
    content
        .replace("<REASONING_SCRATCHPAD>", "<think>")
        .replace("</REASONING_SCRATCHPAD>", "</think>")
}

pub fn has_incomplete_scratchpad(content: &str) -> bool {
    content.contains("<REASONING_SCRATCHPAD>") && !content.contains("</REASONING_SCRATCHPAD>")
}

pub(super) fn text(input: &str, redact: &Redactor<'_>) -> Result<String, String> {
    // Already-rendered transcripts may occur in pasted user messages. Parse
    // the JSON first: a closing tag inside a quoted string is ordinary data.
    let mut remaining = input;
    let mut out = String::new();
    while let Some((offset, tag)) = ["tool_call", "tool_response"]
        .into_iter()
        .filter_map(|tag| remaining.find(&format!("<{tag}>")).map(|i| (i, tag)))
        .min()
    {
        let body = &remaining[offset + tag.len() + 2..];
        let mut stream = serde_json::Deserializer::from_str(body).into_iter::<Value>();
        let Some(Ok(mut value)) = stream.next() else {
            return Err("invalid embedded trajectory JSON".into());
        };
        let rest = body[stream.byte_offset()..]
            .trim_start()
            .strip_prefix(&format!("</{tag}>"))
            .ok_or("missing trajectory closing tag")?;
        out.push_str(&plain(&remaining[..offset], redact)?);
        scrub(&mut value, redact, false)?;
        let encoded = value.to_string().replace('<', "\\u003c");
        out.push_str(&format!("<{tag}>\n{encoded}\n</{tag}>"));
        remaining = rest;
    }
    out.push_str(&plain(remaining, redact)?);
    Ok(out)
}

fn plain(input: &str, redact: &Redactor<'_>) -> Result<String, String> {
    let cleaned = redact(input)?;
    mask_prefixes(&cleaned, &[]).map_err(str::to_owned)
}

/// Scrub leaves before JSON encoding, so replacements cannot damage the
/// quotes or braces inside a tool_call/tool_response block.
pub fn redact_trajectory_value(value: &mut Value, redact: &Redactor<'_>) -> Result<(), String> {
    scrub(value, redact, true)
}

fn scrub(value: &mut Value, redact: &Redactor<'_>, embedded: bool) -> Result<(), String> {
    match value {
        Value::String(s) => {
            *s = if embedded {
                text(s, redact)?
            } else {
                plain(s, redact)?
            }
        }
        Value::Array(items) => {
            for item in items {
                scrub(item, redact, embedded)?;
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if is_sensitive_hook_key(key)
                    || secret_key(key)
                    || key.to_ascii_lowercase().contains("cookie")
                {
                    *item = json!("***");
                } else {
                    scrub(item, redact, embedded)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub struct Sample<'a> {
    pub history: &'a [Value],
    pub user_query: &'a str,
    pub tools: &'a [Value],
    pub model: &'a str,
    pub timestamp: &'a str,
    pub completed: bool,
}

impl Sample<'_> {
    /// Returns a complete line or an error. Nothing is written on failure.
    pub fn jsonl(&self, redact: &Redactor<'_>) -> Result<String, String> {
        let conversations = super::agent_runtime_helpers::convert_to_trajectory_format(
            self.history,
            self.user_query,
            self.tools,
            redact,
        )?;
        let entry = json!({"conversations":conversations,"timestamp":text(self.timestamp,redact)?,"model":text(self.model,redact)?,"completed":self.completed});
        Ok(format!("{entry}\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(history: &[Value]) -> Sample<'_> {
        Sample {
            history,
            user_query: "質問",
            tools: &[],
            timestamp: "2026-01-01T00:00:00",
            model: "local",
            completed: false,
        }
    }
    fn turns(rows: &[Value]) -> Value {
        let line = sample(rows)
            .jsonl(&|s| Ok(s.replace("private", "***")))
            .unwrap();
        let parsed: Value = serde_json::from_str(&line).unwrap();
        parsed["conversations"].clone()
    }
    fn block(row: &Value, tag: &str) -> Value {
        let payload = row["value"]
            .as_str()
            .unwrap()
            .split_once(&format!("<{tag}>"))
            .unwrap()
            .1
            .split_once(&format!("</{tag}>"))
            .unwrap()
            .0;
        serde_json::from_str(payload).unwrap()
    }
    fn call(args: Value) -> Value {
        json!({"role":"assistant","tool_calls":[{"function":{"name":"find","arguments":args}}]})
    }
    #[test]
    fn pasted_blocks_preserve_json_and_hide_keys() {
        let input = r#"private<tool_call>{"arguments":{"token":"hidden","q":"</tool_call>"}}</tool_call><tool_response>{"content":"private"}</tool_response>"#;
        let body = text(input, &|s| Ok(s.replace("private", "***"))).unwrap();
        assert!(!body.contains("hidden") && !body.contains("private"));
        let row = json!({"value":body});
        assert_eq!(block(&row, "tool_call")["arguments"]["q"], "</tool_call>");
        assert_eq!(block(&row, "tool_response")["content"], "***");
    }
    #[test]
    fn truncated_embedded_payload_aborts_export() {
        assert!(text("<tool_call>{", &|s| Ok(s.into())).is_err());
        assert!(text("<tool_response>{}", &|s| Ok(s.into())).is_err());
    }
    #[test]
    fn scratchpad_boundary() {
        assert!(has_incomplete_scratchpad("<REASONING_SCRATCHPAD>"));
        assert!(!has_incomplete_scratchpad(
            "<REASONING_SCRATCHPAD>x</REASONING_SCRATCHPAD>"
        ));
        assert_eq!(
            convert_scratchpad_to_think("</REASONING_SCRATCHPAD>"),
            "</REASONING_SCRATCHPAD>"
        );
    }
    #[test]
    fn query_once_and_native_thinking() {
        let out = turns(&[
            json!({"role":"user","content":"ignored"}),
            json!({"role":"assistant","reasoning":"why","content":"response"}),
            json!({"role":"user","content":"next"}),
        ]);
        assert_eq!(out.as_array().unwrap().len(), 4);
        assert_eq!(out[1]["value"], "質問");
        assert_eq!(out[2]["value"], "<think>\nwhy\n</think>\nresponse");
        assert_eq!(out[3]["value"], "next");
    }
    #[test]
    fn scratchpad_not_duplicated() {
        let out = turns(&[
            Value::Null,
            json!({"role":"assistant","content":"<REASONING_SCRATCHPAD>x</REASONING_SCRATCHPAD>ok"}),
        ]);
        assert_eq!(out[2]["value"], "<think>x</think>ok");
    }
    #[test]
    fn missing_think_and_bad_arguments() {
        let out = turns(&[
            Value::Null,
            call(json!("{bad")),
            json!({"role":"assistant","content":null}),
        ]);
        assert_eq!(block(&out[2], "tool_call")["arguments"], json!({}));
        assert_eq!(out[3]["value"], "<think>\n</think>");
    }
    #[test]
    fn masks_inside_json_without_damaging_syntax() {
        let args = json!({"q":"日本語 </tool_call> \"private\"","api_key":"hide","nested":[{"password":"hidden"}]});
        let out = turns(&[
            Value::Null,
            call(json!(args.to_string())),
            json!({"role":"tool","tool_call_id":"id","content":"{\"Cookie\":\"hidden\",\"count\":2}"}),
        ]);
        let f = block(&out[2], "tool_call");
        assert_eq!(f["arguments"]["q"], "日本語 </tool_call> \"***\"");
        assert_eq!(f["arguments"]["api_key"], "***");
        assert_eq!(f["arguments"]["nested"][0]["password"], "***");
        let response = block(&out[3], "tool_response");
        assert_eq!(response["content"], json!({"Cookie":"***","count":2}));
        assert_eq!(response["tool_call_id"], "id");
        assert_eq!(response["name"], "find");
    }
    #[test]
    fn consecutive_results_and_orphans() {
        let out = turns(&[
            Value::Null,
            call(json!({})),
            json!({"role":"tool","content":"[1]"}),
            json!({"role":"tool","content":"{unfinished"}),
            json!({"role":"user","content":"again"}),
            json!({"role":"tool","content":"orphan"}),
        ]);
        assert_eq!(out.as_array().unwrap().len(), 5);
        let s = out[3]["value"].as_str().unwrap();
        assert_eq!(s.matches("<tool_response>").count(), 2);
        assert!(s.contains("unknown") && s.contains("{unfinished"));
        assert_eq!(block(&out[3], "tool_response")["content"], json!([1]));
        assert!(!out.to_string().contains("orphan"));
    }
    #[test]
    fn no_images_in_multimodal_results_or_user_parts() {
        let image = json!({"type":"input_image","data":"hidden"});
        let rows = [
            Value::Null,
            call(json!({})),
            json!({"role":"tool","content":{"_multimodal":true,"text_summary":"screen","content":[image]}}),
            json!({"role":"user","content":[image]}),
        ];
        let out = turns(&rows);
        assert!(!out.to_string().contains("hidden"));
        assert_eq!(block(&out[3], "tool_response")["content"], "screen");
        assert_eq!(out[4]["value"][0]["text"], "[screenshot]");
        assert_eq!(rows[3]["content"][0], image);
    }
    #[test]
    fn fallback_for_missing_summary() {
        use crate::agent::tool_dispatch_helpers::trajectory_content;
        let mut env = json!({"_multimodal":true,"content":[]});
        assert_eq!(trajectory_content(&env), "[multimodal tool result]");
        env["content"] =
            json!([{"type":"text","text":"one"},{"type":"image"},{"type":"text","text":"two"}]);
        assert_eq!(trajectory_content(&env), "one\ntwo");
    }
    #[test]
    fn error_aborts_export() {
        let rows = [Value::Null, call(json!({"x":"stop"}))];
        let line = sample(&rows).jsonl(&|s| {
            if s == "stop" {
                Err("refused".into())
            } else {
                Ok(s.into())
            }
        });
        assert_eq!(line.unwrap_err(), "refused");
    }
    #[test]
    fn one_line_metadata_and_tools() {
        let tools = [json!({"name":"private","description":"line\nline"})];
        let entry = Sample {
            tools: &tools,
            model: "private",
            completed: true,
            user_query: "ghp_1234567890",
            ..sample(&[])
        };
        let line = entry.jsonl(&|s| Ok(s.replace("private", "***"))).unwrap();
        assert!(line.ends_with('\n'));
        assert_eq!(line.lines().count(), 1);
        assert!(!line.contains("private") && !line.contains("ghp_"));
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["completed"], true);
        assert_eq!(parsed["timestamp"], entry.timestamp);
        assert!(parsed["conversations"][0]["value"]
            .as_str()
            .unwrap()
            .contains("<tools>"));
    }
}
