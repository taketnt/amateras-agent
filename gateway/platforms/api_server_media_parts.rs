//! Validate inline OpenAI-compatible audio and image parts. URLs are never fetched.
use serde_json::{json, Value};
pub const AUDIO_PART_TYPE: &str = "input_audio";
pub fn normalize_image_part(part: &Value) -> Result<Value, &'static str> {
    let image = &part["image_url"];
    let url = image
        .get("url")
        .unwrap_or(image)
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("invalid_image_url:Expected a non-empty image URL.")?;
    if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        if !url
            .get(..11)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:image/"))
            || !url.contains(',')
        {
            return Err("unsupported_content_type:Only image data URLs are supported.");
        }
    } else {
        let Some((scheme, rest)) = url.split_once("://") else {
            return Err("invalid_image_url:Expected an HTTP(S) or image data URL.");
        };
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
            || host.is_empty()
            || host.contains('@')
            || url.contains('\\')
            || url.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("invalid_image_url:Invalid image URL.");
        }
    }
    let mut normalized = json!({"type":"image_url","image_url":{"url":url}});
    let detail = image.get("detail").unwrap_or(&part["detail"]);
    if !detail.is_null() {
        let d = detail
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or("invalid_content_part:Expected non-empty image detail.")?;
        normalized["image_url"]["detail"] = json!(d);
    }
    Ok(normalized)
}
/// Accept only public image fields. Do not forward vendor-specific
/// credential or filesystem fields from a nested URL object.
pub(super) fn validate_local_image(part: &Value) -> Result<(), &'static str> {
    let invalid = "unsupported_request";
    if part
        .as_object()
        .ok_or(invalid)?
        .keys()
        .any(|k| !matches!(k.as_str(), "type" | "image_url" | "detail"))
    {
        return Err(invalid);
    }
    if let Some(image) = part["image_url"].as_object() {
        if image
            .keys()
            .any(|k| !matches!(k.as_str(), "url" | "detail"))
            || (image.contains_key("detail") && part.get("detail").is_some())
        {
            return Err(invalid);
        }
    }
    let image = normalize_image_part(part).map_err(|_| invalid)?;
    let url = image["image_url"]["url"].as_str().ok_or(invalid)?;
    if url
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
    {
        let (mime, payload) = url.split_once(',').ok_or(invalid)?;
        if !matches!(
            mime.to_ascii_lowercase().as_str(),
            "data:image/png;base64"
                | "data:image/jpeg;base64"
                | "data:image/webp;base64"
                | "data:image/gif;base64"
        ) || !valid_base64(payload)
        {
            return Err(invalid);
        }
    }
    Ok(())
}
/// Inline audio is passed to the selected provider unchanged. Never
/// resolve file IDs or remote URLs and never silently ignore extra fields.
pub(super) fn validate_local_audio(part: &Value) -> Result<(), &'static str> {
    let invalid = "unsupported_request";
    let fields = part.as_object().ok_or(invalid)?;
    if fields.len() != 2 {
        return Err(invalid);
    }
    if let Some(raw) = fields.get("input_audio") {
        if raw
            .as_object()
            .is_none_or(|m| m.len() != 2 || !m.contains_key("data") || !m.contains_key("format"))
        {
            return Err(invalid);
        }
    } else if !part["audio_url"].is_string() {
        return Err(invalid);
    }
    // The normalizer checks format and base64 during message conversion.
    Ok(())
}
fn valid_base64(s: &str) -> bool {
    let core = s.trim_end_matches('=');
    !core.is_empty()
        && s.len() % 4 == 0
        && s.len() - core.len() <= 2
        && core
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}
pub fn normalize_audio_part(part: &Value) -> Result<Value, &'static str> {
    if !part["file_id"].is_null() {
        return Err("unsupported_content_type:Audio must be inline.");
    }
    let a = &part["input_audio"];
    let (data, format) = if a.is_object() {
        (
            a["data"].as_str().unwrap_or("").trim(),
            a["format"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase(),
        )
    } else {
        let (header, data) = part["audio_url"]
            .as_str()
            .and_then(|s| s.trim().split_once(','))
            .ok_or("invalid_content_part:Expected inline base64 audio.")?;
        let header = header.to_ascii_lowercase();
        let mime = header
            .strip_prefix("data:")
            .and_then(|s| s.strip_suffix(";base64"))
            .ok_or("invalid_content_part:Expected an audio data URL.")?;
        let fmt = match mime.split(';').next().unwrap_or("").trim() {
            "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
            "audio/mpeg" | "audio/mp3" => "mp3",
            _ => "",
        };
        (data.trim(), fmt.into())
    };
    if !matches!(format.as_str(), "wav" | "mp3") {
        return Err("unsupported_content_type:Audio must be wav or mp3.");
    }
    if !valid_base64(data) {
        return Err("invalid_content_part:Audio data must be valid base64.");
    }
    Ok(json!({"type":AUDIO_PART_TYPE,"input_audio":{"data":data,"format":format}}))
}
pub fn messages_carry_audio(messages: &[Value]) -> bool {
    messages.iter().any(|m| {
        m["content"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v["type"] == AUDIO_PART_TYPE))
    })
}
pub fn audio_refusal(messages: &[Value], native: impl FnOnce() -> Option<bool>) -> Option<Value> {
    (messages_carry_audio(messages) && native()!=Some(true)).then(||json!({"error":{"type":"invalid_request_error","code":"unsupported_content_type","message":"The selected route does not accept inline audio."}}))
}

crate::native::inputs::fields! {
    Payload {
        data,
        format || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        audio_url,
        detail,
        file_id,
        image_url,
        input_audio,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Overrides {
        requested_model,
    }
}

crate::native::inputs::required! {
    ImagePart {
        image_url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ImageRef {
        url,
    }
    Rk {
        api_mode || "",
    }
}

crate::native::inputs::checks! {
    Part {
        has_file_id ["file_id"] truthy,
    }
}

crate::native::inputs::normalized! {
    Payload {
        format_strip_lower ["format"] trim_lower true true => "",
    }
}
