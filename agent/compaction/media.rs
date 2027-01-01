pub use super::context_accounting::*;
use crate::session_rules::replay_blocks::{resync_ordered_sidecar, Sidecar};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    ops::Range,
};
pub const MAX_KEEP_TOOL_IMAGES: usize = 3;
pub const IMAGE_SHRINK_TARGET_BYTES: usize = 4 * 1024 * 1024;
pub type ImageSnapshot = BTreeMap<(usize, usize), String>;
pub type RouteKey = [String; 3];
pub fn route_cache_key(provider: &str, url: &str, model: &str) -> RouteKey {
    [
        provider.trim().to_lowercase(),
        url.trim().trim_end_matches('/').to_lowercase(),
        model.trim().to_lowercase(),
    ]
}
fn image(part: &Value) -> bool {
    matches!(
        part["type"].as_str(),
        Some("image" | "input_image" | "image_url")
    )
}
fn image_url(part: &Value) -> Option<&str> {
    part["image_url"]["url"]
        .as_str()
        .or_else(|| part["image_url"].as_str())
}
fn parts(row: &Value) -> &[Value] {
    let content = &row["content"];
    let p = if content["_multimodal"] == true {
        &content["content"]
    } else {
        content
    };
    p.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn has_images(row: &Value) -> bool {
    parts(row).iter().any(image)
}
fn strip(row: &mut Value, tool: bool) {
    let content = &row["content"];
    let replacement = if content["_multimodal"] == true {
        let text = content["text_summary"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("[screenshot removed to save context]");
        json!(format!(
            "[screenshot removed] {}",
            text.chars().take(200).collect::<String>()
        ))
    } else {
        let label = if tool {
            "[screenshot removed to save context]"
        } else {
            "[Attached image — stripped after compression]"
        };
        Value::Array(
            parts(row)
                .iter()
                .map(|p| {
                    if image(p) {
                        json!({"type":"text","text":label})
                    } else {
                        p.clone()
                    }
                })
                .collect(),
        )
    };
    row["content"] = replacement;
    let text = row["content"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            parts(row)
                .iter()
                .filter_map(|p| p["text"].as_str().or_else(|| p.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        });
    let audio = parts(row)
        .iter()
        .any(|p| matches!(p["type"].as_str(), Some("audio" | "input_audio")));
    if let Some(map) = row.as_object_mut() {
        map.remove("api_content");
        map.remove("codex_message_items");
        for key in ["anthropic_content_blocks", "bedrock_content_blocks"] {
            if audio {
                map.remove(key);
                continue;
            }
            if let (Some(Value::Array(blocks)), Some(spec)) =
                (map.get_mut(key), Sidecar::from_key(key))
            {
                *blocks = resync_ordered_sidecar(blocks, &text, spec);
            }
        }
    }
}
pub fn retire_stale_tool_result_images(
    rows: &mut [Value],
    keep: usize,
    spared: Range<usize>,
) -> usize {
    let mut seen = 0;
    let mut count = 0;
    for (i, row) in rows.iter_mut().enumerate().rev() {
        if row["role"] == "tool" && has_images(row) {
            seen += 1;
            if seen > keep && !spared.contains(&i) {
                strip(row, true);
                count += 1;
            }
        }
    }
    count
}
pub fn strip_historical_media(rows: &[Value], spared: Range<usize>) -> Vec<Value> {
    let newest = |role: &str| {
        rows.iter()
            .rposition(|r| r["role"] == role && has_images(r))
    };
    let user = newest("user");
    let tool = newest("tool");
    let mut out = rows.to_vec();
    for (i, row) in out.iter_mut().enumerate() {
        if !spared.contains(&i)
            && has_images(row)
            && (user.is_some_and(|u| i < u)
                || (user == Some(0) && i == 0 && tool.is_some_and(|t| t > 0))
                || (row["role"] == "tool" && tool != Some(i)))
        {
            strip(row, false);
        }
    }
    out
}
pub fn summary_part_text(part: &Value) -> String {
    if let Some(s) = part.as_str() {
        return s.into();
    }
    if part["type"] == "text" {
        return part["text"].as_str().unwrap_or_default().into();
    }
    if image(part) {
        if let Some(s) = image_url(part)
            .or_else(|| part["url"].as_str())
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        {
            return format!("[image: {s}]");
        }
        return "[image]".into();
    }
    format!("[{}]", part["type"].as_str().unwrap_or("attachment"))
}
pub fn evict_stale_outbound_tool_images(
    rows: &mut [Value],
    retired: &mut HashSet<String>,
    many_image_safe: bool,
) -> usize {
    use crate::agent::image_eviction_policy::{latched_retire_count, ImageBudget, ImageLoad};
    let mut carriers = Vec::new();
    let mut indexes = Vec::new();
    let mut ids = Vec::new();
    let mut reserved = ImageLoad::default();
    for (i, row) in rows.iter().enumerate().rev() {
        let mut load = ImageLoad::default();
        for part in parts(row).iter().filter(|v| image(v)) {
            if row["role"] == "tool" {
                load.add_part(part)
            } else {
                reserved.add_part(part)
            }
        }
        if load.blocks > 0 {
            carriers.push(load);
            indexes.push(i);
            ids.push(row["tool_call_id"].as_str());
        }
    }
    let cut = ImageBudget::new(many_image_safe).retire_count(&carriers, reserved);
    let cut = latched_retire_count(cut, &ids, retired);
    for i in &indexes[indexes.len() - cut..] {
        strip(&mut rows[*i], true);
    }
    cut
}

pub(crate) fn prepare_outbound_images(rows: &mut [Value], retired: &mut HashSet<String>) -> usize {
    use crate::agent::image_eviction_policy::{
        source, within_many_image_limit, OUTBOUND_IMAGE_LIMIT,
    };
    let images = rows.iter().flat_map(parts).filter(|p| image(p));
    // Only inspect dimensions if they change the ceiling.
    let safe = images.clone().take(OUTBOUND_IMAGE_LIMIT + 1).count() > OUTBOUND_IMAGE_LIMIT
        && images.map(source).all(within_many_image_limit);
    evict_stale_outbound_tool_images(rows, retired, safe)
}
pub fn parse_payload_limit_bytes(error: &str) -> Option<usize> {
    let lower = error.to_ascii_lowercase();
    let b = lower.as_bytes();
    let mut answer = None;
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit()
            || (i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
        {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1
        }
        if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1
            }
        }
        let num = lower[start..i].parse::<f64>().unwrap_or_default();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1
        }
        let scale = match &lower[start..i] {
            "byte" | "bytes" => 1,
            "kb" | "kib" => 1024,
            "mb" | "mib" => 1048576,
            "gb" | "gib" => 1073741824,
            _ => continue,
        };
        let n = (num * scale as f64) as usize;
        if (65536..=536870912).contains(&n) {
            answer = Some(answer.map_or(n, |m: usize| m.min(n)));
        }
    }
    answer
}
pub fn extract_part_data_url(part: &Value) -> Option<String> {
    if part["type"] == "image" && part["source"]["type"] == "base64" {
        let src = &part["source"];
        let mime = src["media_type"]
            .as_str()
            .filter(|s| s.starts_with("image/"))
            .unwrap_or("image/jpeg");
        let data = src["data"].as_str().filter(|s| !s.is_empty())?;
        return Some(format!("data:{mime};base64,{data}"));
    }
    if matches!(part["type"].as_str(), Some("image_url" | "input_image")) {
        image_url(part)
            .filter(|u| u.starts_with("data:"))
            .map(str::to_owned)
    } else {
        None
    }
}
fn replace(part: &mut Value, url: &str) -> bool {
    let Some((head, data)) = url.split_once(',') else {
        return false;
    };
    if !head.starts_with("data:image/") || data.is_empty() {
        return false;
    }
    if part["type"] == "image" {
        part["source"]["media_type"] = json!(head[5..].split(';').next());
        part["source"]["data"] = json!(data);
    } else if part["image_url"].is_object() {
        part["image_url"]["url"] = json!(url);
    } else {
        part["image_url"] = json!(url);
    }
    true
}
pub fn snapshot_image_urls(rows: &[Value]) -> ImageSnapshot {
    let mut out = ImageSnapshot::new();
    for (i, r) in rows.iter().enumerate() {
        if let Some(a) = r["content"].as_array() {
            for (j, p) in a.iter().enumerate() {
                if let Some(u) = extract_part_data_url(p) {
                    out.insert((i, j), u);
                }
            }
        }
    }
    out
}
pub fn collect_image_url_replacements(
    before: &ImageSnapshot,
    rows: &[Value],
) -> BTreeMap<String, String> {
    snapshot_image_urls(rows)
        .into_iter()
        .filter_map(|(k, new)| {
            before
                .get(&k)
                .filter(|&old| old != &new)
                .map(|old| (old.clone(), new))
        })
        .collect()
}
pub fn compute_payload_image_target_bytes(
    rows: &[Value],
    total: usize,
    error: &str,
    aggressive: bool,
) -> Option<usize> {
    let mut lengths: Vec<_> = snapshot_image_urls(rows)
        .values()
        .map(String::len)
        .collect();
    let n = lengths.len();
    if n == 0 {
        return None;
    }
    let sum: usize = lengths.iter().sum();
    let limit = parse_payload_limit_bytes(error);
    let other = total.saturating_sub(sum);
    let crosses = limit.is_some_and(|k| other < k && k <= total);
    let pct = |v: usize, p: usize| v.saturating_mul(p) / 100;
    if !crosses && (sum < 262144 || (sum < 1048576 && sum < pct(total, 15))) {
        return None;
    }
    let mut min = 131072;
    let mut budget = if aggressive {
        1572864.min(pct(sum, 40))
    } else {
        IMAGE_SHRINK_TARGET_BYTES.min(pct(sum, 45))
    };
    if let Some(k) = limit {
        let safe = pct(k, 70);
        if other >= k && sum < safe {
            return None;
        }
        let room = if aggressive {
            pct(k.saturating_sub(other), 60)
        } else if other < safe {
            safe - other
        } else {
            pct(k.saturating_sub(other), 85)
        };
        if crosses && room > 0 {
            min = (room / n).clamp(16384, 131072);
        }
        if !aggressive {
            budget = room.max(min * n).min(pct(sum, 65));
        }
    }
    lengths.sort_unstable();
    for (i, &size) in lengths.iter().enumerate() {
        let share = budget / (n - i);
        if size > share {
            let target = share.clamp(min, IMAGE_SHRINK_TARGET_BYTES);
            return (lengths[n - 1] > target).then_some(target);
        }
        budget -= size;
    }
    None
}

fn url_digest(url: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    if url.is_ascii() {
        return Sha256::digest(url.as_bytes()).into();
    }
    let ascii: Vec<u8> = url
        .chars()
        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
        .collect();
    Sha256::digest(ascii).into()
}

#[derive(Default)]
pub struct ImageCache {
    entries: VecDeque<(RouteKey, [u8; 32], String)>,
}
impl ImageCache {
    pub fn has_cached_image_shrinks(&self) -> bool {
        !self.entries.is_empty()
    }
    pub fn record_shrunk_image_replacements(
        &mut self,
        route: &RouteKey,
        changes: &BTreeMap<String, String>,
        active: &ImageSnapshot,
    ) {
        if changes.is_empty() {
            return;
        }
        let mut protected = HashSet::new();
        for (src, dst) in changes {
            if src.is_empty() || dst.is_empty() || src == dst {
                continue;
            }
            let mut chained = false;
            for _ in 0..self.entries.len() {
                let Some((key, digest, value)) = self.entries.pop_front() else {
                    break;
                };
                if &key == route && value == *src {
                    chained = true;
                    protected.insert(digest);
                    self.entries.push_back((key, digest, dst.clone()));
                } else {
                    self.entries.push_back((key, digest, value));
                }
            }
            if !chained {
                let digest = url_digest(src);
                self.entries
                    .retain(|(key, id, _)| key != route || *id != digest);
                self.entries.push_back((route.clone(), digest, dst.clone()));
                protected.insert(digest);
            }
        }
        let active: HashSet<&str> = active
            .values()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        let digests: HashSet<_> = active.iter().map(|s| url_digest(s)).collect();
        let mut pinned = VecDeque::new();
        let mut old = VecDeque::new();
        for (key, id, value) in self.entries.drain(..) {
            if &key == route
                && (protected.contains(&id)
                    || digests.contains(&id)
                    || active.contains(value.as_str()))
            {
                pinned.push_back((key, id, value));
            } else {
                old.push_back((key, id, value));
            }
        }
        while !old.is_empty() && old.len() + pinned.len() > 32 {
            old.pop_front();
        }
        old.append(&mut pinned);
        self.entries = old;
    }
    pub fn apply_cached_image_shrinks(&mut self, route: &RouteKey, rows: &mut [Value]) -> usize {
        if self.entries.is_empty() {
            return 0;
        }
        let mut count = 0;
        for ((i, j), src) in snapshot_image_urls(rows) {
            let digest = url_digest(&src);
            if let Some(index) = self
                .entries
                .iter()
                .position(|(k, u, v)| k == route && u == &digest && v != &src)
            {
                if let Some(entry) = self.entries.remove(index) {
                    if replace(&mut rows[i]["content"][j], &entry.2) {
                        count += 1;
                    }
                    self.entries.push_back(entry);
                }
            }
        }
        count
    }
    /// The codec receives an inline image and the target encoded size. No file or network access.
    pub fn shrink_and_cache_image_parts(
        &mut self,
        route: &RouteKey,
        rows: &mut [Value],
        target: usize,
        allow_partial: bool,
        mut resize: impl FnMut(&str, usize) -> Option<String>,
    ) -> bool {
        let target = if target == 0 {
            IMAGE_SHRINK_TARGET_BYTES
        } else {
            target
        };
        let before = snapshot_image_urls(rows);
        let mut failed = false;
        let mut bytes = 0usize;
        let mut saved = 0usize;
        for (&(i, j), src) in &before {
            bytes += src.len();
            if src.len() <= target {
                continue;
            }
            if let Some(dst) = resize(src, target).filter(|s| s.len() < src.len()) {
                if replace(&mut rows[i]["content"][j], &dst) {
                    saved += src.len() - dst.len();
                    continue;
                }
            }
            failed = true;
        }
        if saved == 0 || failed && (!allow_partial || saved <= bytes / 20) {
            return false;
        }
        self.record_shrunk_image_replacements(
            route,
            &collect_image_url_replacements(&before, rows),
            &before,
        );
        true
    }
}

pub fn lookup_image_suffix_by_mime(key: &str) -> Option<&'static str> {
    match key {
        "image/png" => Some(".png"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        "image/jpeg" | "image/jpg" => Some(".jpg"),
        "image/bmp" => Some(".bmp"),
        _ => None,
    }
}

crate::native::patterns::compiled!(
    BYTE_SIZE_PATTERN,
    r#"(?i)\b(\d+(?:\.\d+)?)\s*(bytes?|kib|kb|mib|mb|gib|gb)\b"#
);

crate::native::inputs::fields! {
    Message {
        role,
    }
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Content {
        content,
        multimodal ["_multimodal"],
        text_summary,
    }
    Part {
        image_url,
        source,
        text => "",
        type_field ["type"],
        url,
    }
}

pub const MIN_413_IMAGE_BYTES: usize = 256 * 1024;
pub const MIN_413_PER_IMAGE_BYTES: usize = 128 * 1024;
pub const DEFAULT_413_TOTAL_IMAGE_BUDGET: usize = 4 * 1024 * 1024;
pub const AGGRESSIVE_413_TOTAL_IMAGE_BUDGET: usize = 1536 * 1024;
pub const PAYLOAD_LIMIT_MIN_BYTES: usize = 64 * 1024;
pub const PAYLOAD_LIMIT_MAX_BYTES: usize = 512 * 1024 * 1024;
pub const SHRUNK_IMAGE_CACHE_MAX: usize = 32;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Source {
        data,
        media_type || "image/jpeg",
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ImageValue {
        url,
    }
}

crate::native::inputs::assign! {
    Msg {
        set_content ["content"],
    }
    ResizeKwargs {
        set_force_jpeg ["force_jpeg"] => true,
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_tool ["role"] eq => "tool",
    }
    Msg {
        role_is_not_tool ["role"] ne => "tool",
        role_is_tool ["role"] eq => "tool",
    }
    Source {
        type_is_not_base64 ["type"] ne => "base64",
    }
}
