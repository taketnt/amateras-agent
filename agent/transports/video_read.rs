//! Client-side video range requests. Resolution is limited to attachments
//! verified by the host. Decoding is injected and never spawns a process here.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const VIDEO_READ_TOOL: &str = "video_read";
pub const MAX_FRAMES: usize = 240;
pub const MAX_SIDE: u64 = 2048;
pub const MAX_RESULT_B64: usize = 40 * 1024 * 1024;
const MARKER: &str = "video_read result ";
const UNAVAILABLE: &str = "The video is no longer available to read.";
pub fn wire_tool() -> Value {
    json!({"type":"video_read","execution":"client"})
}
pub fn model_reads_video(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let Some(tail) = lower
        .rsplit('/')
        .next()
        .and_then(|s| s.strip_prefix("gpt-6.3-astra"))
    else {
        return false;
    };
    let tail = tail.strip_prefix("-pro").unwrap_or(tail);
    tail.is_empty()
        || tail.len() == 11
            && tail.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 0 | 5 | 8) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
}
pub fn video_id_for(path: &str) -> String {
    format!("v-{}", &format!("{:x}", Sha256::digest(path))[..10])
}
fn part_text(p: &Value) -> Option<&str> {
    match p["type"].as_str() {
        Some("text" | "input_text") => p["text"].as_str(),
        _ => None,
    }
}
fn group_path(part: &Value) -> Option<&str> {
    let path = part_text(part)?
        .strip_prefix("[Video frames from ")?
        .rsplit_once(" | ")?
        .0;
    (!path.is_empty() && !path.contains("://") && !path.starts_with("//")).then_some(path)
}
pub fn replace_video_groups(
    content: &[Value],
    verify: impl Fn(&str, &[Value]) -> bool,
) -> (Vec<Value>, usize) {
    let mut out = vec![];
    let mut count = 0;
    let mut skip = false;
    for (i, p) in content.iter().enumerate() {
        if part_text(p).is_some() {
            skip = false
        }
        if let Some(path) = group_path(p).filter(|path| verify(path, &content[i + 1..])) {
            let video_id = video_id_for(path);
            out.push(json!({"type":"text","text":format!("[Video {video_id} | read it with video_read]")}));
            out.push(
                json!({"type":"input_video_reference","execution":"client","video_id":video_id}),
            );
            count += 1;
            skip = true;
        } else if !skip || !matches!(p["type"].as_str(), Some("input_image" | "image_url")) {
            out.push(p.clone())
        }
    }
    (out, count)
}
pub fn conversation_videos(
    messages: &[Value],
    verify: impl Fn(&str, &[Value]) -> bool,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for msg in messages.iter().filter(|m| m["role"] == "user") {
        let Some(parts) = msg["content"].as_array() else {
            continue;
        };
        for (i, p) in parts.iter().enumerate() {
            if let Some(path) = group_path(p).filter(|path| verify(path, &parts[i + 1..])) {
                if out
                    .insert(video_id_for(path), path.to_owned())
                    .is_some_and(|old| old != path)
                {
                    return Err("Ambiguous video identifier".into());
                }
            }
        }
    }
    Ok(out)
}
pub fn tool_call_from_item(item: &Value) -> (String, String) {
    let mut args = item.clone();
    if let Some(map) = args.as_object_mut() {
        map.remove("call_id");
    }
    (
        item["call_id"].as_str().unwrap_or("").to_owned(),
        args.to_string(),
    )
}
pub fn call_item(arguments: &Value, wire_id: &str) -> Option<Value> {
    let mut args = if let Some(s) = arguments.as_str() {
        serde_json::from_str::<Value>(s).ok()?
    } else {
        arguments.clone()
    };
    if !matches!(
        args["type"].as_str(),
        Some("video_metadata_call" | "video_read_call")
    ) {
        return None;
    }
    args["call_id"] = json!(wire_id);
    args["execution"] = json!("client");
    Some(args)
}
pub fn output_item(call_type: &str, wire_id: &str, content: &Value) -> Value {
    let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let text = content.as_str().map(str::to_owned).unwrap_or_else(|| {
        parts
            .iter()
            .filter_map(part_text)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let error = if text.is_empty() {
        UNAVAILABLE.into()
    } else {
        text.chars().take(300).collect::<String>()
    };
    let mut out = json!({"type":format!("{call_type}_output"),"call_id":wire_id,"execution":"client","output":error});
    if call_type == "video_metadata_call" {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            if v.get("duration_seconds").is_some() {
                out["output"] = v
            }
        }
        return out;
    }
    out["status"] = json!("completed");
    let Some(meta) = text
        .split_once(MARKER)
        .and_then(|(_, s)| s.lines().next())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return out;
    };
    let mut payload = json!({});
    let images = parts
        .iter()
        .filter(|p| matches!(p["type"].as_str(), Some("input_image" | "image_url")))
        .filter_map(|p| {
            p["image_url"]["url"]
                .as_str()
                .or_else(|| p["image_url"].as_str())
        })
        .filter(|url| url.starts_with("data:image/"))
        .collect::<Vec<_>>();
    if let Some(stamps) = meta["timestamps"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() == images.len())
    {
        payload["frames"] = Value::Array(
            stamps
                .iter()
                .zip(images)
                .map(|(t, url)| json!({"timestamp_seconds":t,"image_url":url}))
                .collect(),
        )
    }
    if let Some(start) = meta["audio_start"].as_f64() {
        if let Some(data) = parts.iter().find_map(|p| p["input_audio"]["data"].as_str()) {
            payload["audio"] =
                json!({"start_seconds":start,"audio_url":format!("data:audio/wav;base64,{data}")})
        }
    }
    out["output"] = if payload == json!({}) {
        json!(UNAVAILABLE)
    } else {
        payload
    };
    out
}
pub struct ReadPlan {
    pub start: f64,
    pub end: f64,
    pub fps: f64,
    pub frames: bool,
    pub audio: bool,
    pub width: u64,
    pub height: u64,
    pub frame_budget: usize,
}
pub fn preflight(args: &Value, metadata: &Value) -> Result<ReadPlan, String> {
    let num = |v: &Value, default: f64| {
        if v.is_null() {
            Ok(default)
        } else {
            v.as_f64()
                .filter(|v| v.is_finite())
                .ok_or("Invalid video range")
        }
    };
    let start = num(&args["start_seconds"], 0.)?.max(0.);
    let duration = num(&metadata["duration_seconds"], 0.)?;
    let end = num(
        &args["end_seconds"],
        if duration > 0. { duration } else { start + 1. },
    )?;
    let end = if duration > 0. {
        end.min(duration)
    } else {
        end
    };
    if end <= start {
        return Err("Empty video range".into());
    }
    let modalities = args["modalities"].as_array();
    if !args["modalities"].is_null() && modalities.is_none() {
        return Err("Invalid modalities".into());
    }
    let frames = modalities.is_none_or(|m| m.contains(&json!("frames")));
    let audio =
        metadata["has_audio"] == true && modalities.is_none_or(|m| m.contains(&json!("audio")));
    let fps = num(&args["frames"]["fps"], 1.)?;
    if (!frames && !audio)
        || (frames && (fps <= 0. || fps > 60. || (end - start) * fps > MAX_FRAMES as f64))
        || (audio && end - start > 600.)
    {
        return Err("Video read exceeds limits".into());
    }
    let reserve = if audio {
        ((end - start).max(0.0125) * 32000. * 4. / 3.) as usize + 1024
    } else {
        0
    };
    let dim = |k: &str| {
        args["frames"]["size"][k]
            .as_u64()
            .unwrap_or(0)
            .min(MAX_SIDE)
    };
    Ok(ReadPlan {
        start,
        end,
        fps,
        frames,
        audio,
        width: dim("width"),
        height: dim("height"),
        frame_budget: MAX_RESULT_B64.saturating_sub(reserve),
    })
}
pub struct DecodedRange {
    pub jpeg_base64: Vec<String>,
    pub wav_base64: Option<String>,
}
pub fn serve(
    args: &Value,
    verified: &BTreeMap<String, String>,
    approve: impl FnOnce(&str, &Value) -> bool,
    metadata: impl FnOnce(&str) -> Result<Value, String>,
    decode: impl FnOnce(&str, &ReadPlan) -> Result<DecodedRange, String>,
) -> Result<Value, String> {
    let id = args["video_id"].as_str().ok_or("Missing video_id")?;
    let path = verified.get(id).ok_or("Unknown video_id")?;
    if !matches!(
        args["type"].as_str(),
        Some("video_metadata_call" | "video_read_call")
    ) || !approve(path, args)
    {
        return Err("Video read refused".into());
    }
    let meta = metadata(path)?;
    if args["type"] == "video_metadata_call" {
        return Ok(json!(meta.to_string()));
    }
    let plan = preflight(args, &meta)?;
    let decoded = decode(path, &plan)?;
    if decoded.jpeg_base64.len() > MAX_FRAMES
        || (!plan.frames && !decoded.jpeg_base64.is_empty())
        || (!plan.audio && decoded.wav_base64.is_some())
    {
        return Err("Unexpected decoder output".into());
    }
    let mut parts = vec![];
    let mut stamps = vec![];
    let mut used = 0usize;
    for (i, data) in decoded.jpeg_base64.into_iter().enumerate() {
        let t = plan.start + (i as f64 / plan.fps);
        used = used.saturating_add(data.len() + 32);
        if used > plan.frame_budget || t >= plan.end {
            break;
        }
        stamps.push((1000. * t).round() / 1000.);
        parts.push(json!({"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{data}")}}));
    }
    let mut record = json!({"video_id":id,"start":plan.start,"end":plan.end,"timestamps":stamps});
    if let Some(data) = decoded.wav_base64 {
        if data.len() > MAX_RESULT_B64 {
            return Err("Audio too large".into());
        }
        record["audio_start"] = json!(plan.start);
        parts.push(json!({"type":"input_audio","input_audio":{"data":data,"format":"wav"}}));
    }
    if parts.is_empty() || parts.iter().map(|p| p.to_string().len()).sum::<usize>() > MAX_RESULT_B64
    {
        return Err("Empty or oversized video read".into());
    }
    let summary = format!(
        "[video_read {id} {}-{}s: {} frames]",
        plan.start,
        plan.end,
        stamps.len()
    );
    parts.insert(
        0,
        json!({"type":"text","text":format!("{summary}\n{MARKER}{record}")}),
    );
    Ok(json!({"_multimodal":true,"content":parts,"text_summary":summary}))
}

crate::native::patterns::compiled!(
    MODEL_SUFFIX_PATTERN,
    r#"^(?:-pro)?(?:-\d{4}-\d{2}-\d{2})?$"#
);

crate::native::inputs::fields! {
    Args {
        end_seconds,
        frames || {},
        modalities,
        start_seconds || 0,
        type_field ["type"],
    }
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        format || {},
        streams,
    }
    Part {
        text,
        type_field ["type"],
    }
}
