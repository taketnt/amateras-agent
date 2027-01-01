//! Local adapter helpers. Scope each cache and tracker to a single profile/adapter pair.
pub use super::base_chunking::chunk_markdown_message;
use super::event::{command_name, MessageEvent};
use crate::{
    gateway::{
        config::messaging,
        platform_adapter::{Dispatch, PlatformSettings},
    },
    utils::files::atomic_json_write,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::{Path, PathBuf},
};

pub struct MessageDeduplicator {
    seen: HashMap<String, f64>,
    capacity: usize,
    ttl: f64,
}
impl Default for MessageDeduplicator {
    fn default() -> Self {
        Self::new(2000, 300.0)
    }
}
impl MessageDeduplicator {
    pub fn new(capacity: usize, ttl: f64) -> Self {
        Self {
            seen: HashMap::new(),
            capacity,
            ttl: ttl.max(0.0),
        }
    }
    pub fn contains(&mut self, id: &str, now: f64) -> bool {
        if id.is_empty() || !now.is_finite() {
            return false;
        }
        if self.seen.get(id).is_some_and(|t| now - *t < self.ttl) {
            return true;
        }
        self.discard(id);
        false
    }
    pub fn is_duplicate(&mut self, id: &str, now: f64) -> bool {
        if self.contains(id, now) {
            return true;
        }
        if !id.is_empty() && now.is_finite() {
            self.seen.insert(id.into(), now);
            if self.seen.len() > self.capacity {
                self.prune(now)
            }
        }
        false
    }
    fn prune(&mut self, now: f64) {
        self.seen.retain(|_, t| *t > now - self.ttl);
        if self.seen.len() > self.capacity {
            let mut times: Vec<_> = self.seen.iter().map(|(k, v)| (*v, k.clone())).collect();
            times.sort_by(|(a, x), (b, y)| a.total_cmp(b).then(x.cmp(y)));
            let remove = times.len() - self.capacity;
            for (_, k) in times.into_iter().take(remove) {
                self.seen.remove(&k);
            }
        }
    }
    pub fn clear(&mut self) {
        self.seen.clear()
    }
    pub fn discard(&mut self, id: &str) {
        self.seen.remove(id);
    }
    pub fn absorb(&mut self, old: &Self, now: f64) {
        if !now.is_finite() {
            return;
        }
        self.prune(now);
        for (id, time) in &old.seen {
            if *time > now - self.ttl {
                self.seen.entry(id.clone()).or_insert(*time);
            }
        }
        self.prune(now)
    }
}
pub fn carry_inbound_dedup(
    old: &HashMap<String, MessageDeduplicator>,
    current: &mut HashMap<String, MessageDeduplicator>,
    now: f64,
) {
    for (name, cache) in current {
        if let Some(previous) = old.get(name) {
            cache.absorb(previous, now)
        }
    }
}
pub fn hand_over_held_inbound(from: &mut VecDeque<MessageEvent>, to: &mut VecDeque<MessageEvent>) {
    from.append(to);
    std::mem::swap(from, to);
}
pub fn bounded_put<T>(store: &mut VecDeque<(String, T)>, key: String, value: T, cap: usize) {
    store.retain(|(k, _)| k != &key);
    store.push_back((key, value));
    while store.len() > cap {
        store.pop_front();
    }
}
pub struct ThreadParticipationTracker {
    path: PathBuf,
    ids: VecDeque<String>,
    max: usize,
}
impl ThreadParticipationTracker {
    pub fn open(home: &Path, platform: &str, max: usize) -> io::Result<Self> {
        if !home.is_absolute() || !messaging(platform) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let path = home.join(format!("{platform}_threads.json"));
        if path.is_symlink() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut ids = VecDeque::new();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let stored: Vec<String> =
                    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
                for id in stored.into_iter().rev().take(max) {
                    if !ids.contains(&id) {
                        ids.push_front(id)
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        Ok(Self { path, ids, max })
    }
    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|v| v == id)
    }
    pub fn mark(&mut self, id: &str) -> io::Result<()> {
        if id.is_empty() {
            return Ok(());
        }
        let mut ids = self.ids.clone();
        ids.retain(|s| s != id);
        ids.push_back(id.to_owned());
        while ids.len() > self.max {
            ids.pop_front();
        }
        atomic_json_write(&self.path, &json!(ids))?;
        self.ids = ids;
        Ok(())
    }
    pub fn clear(&mut self) -> io::Result<()> {
        atomic_json_write(&self.path, &json!([]))?;
        self.ids.clear();
        Ok(())
    }
}
pub fn tag_safe_display_name(value: &str) -> String {
    value
        .chars()
        .filter(|&c| !matches!(c,'['|']'|'|'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn display_width(s: &str) -> usize {
    s.chars().map(|c|if matches!(c as u32,0x1100..=0x115f|0x2329..=0x232a|0x2e80..=0xa4cf|0xac00..=0xd7a3|0xf900..=0xfaff|0xfe10..=0xfe19|0xfe30..=0xfe6f|0xff01..=0xff60|0xffe0..=0xffe6|0x1f300..=0x1faff|0x20000..=0x3fffd){2}else{1}).sum()
}
fn shorten(value: &str, budget: usize) -> String {
    let n = value.chars().count();
    if n <= budget {
        return value.to_owned();
    }
    if budget == 0 {
        return String::new();
    }
    let prefix: String = value.chars().take(budget / 2).collect();
    let suffix: String = value.chars().skip(n - (budget - 1) / 2).collect();
    format!("{}…{}", prefix.trim_end(), suffix.trim_start())
}
pub fn numbered_clarify_choices(
    choices: &[String],
    cols: usize,
    max: Option<usize>,
) -> Option<String> {
    if choices.iter().all(|v| display_width(v.trim()) <= cols) {
        return None;
    }
    let mut budget = choices.iter().map(|v| v.chars().count()).max().unwrap_or(1);
    loop {
        let rows = choices
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{}. {}", i + 1, shorten(v.trim(), budget)))
            .collect::<Vec<_>>()
            .join("\n");
        if budget <= 1 || max.is_none_or(|m| rows.chars().count() <= m) {
            return Some(rows);
        }
        budget = (budget * 4 / 5).max(1);
    }
}
pub fn clarify_text_with_choices(
    head: &str,
    choices: &[String],
    limit: usize,
    cols: usize,
) -> (String, bool) {
    let room = limit
        .saturating_sub(head.chars().count() + 2)
        .max(limit / 2);
    match numbered_clarify_choices(choices, cols, Some(room)) {
        None => (shorten(head, limit), false),
        Some(rows) => {
            let n = limit.saturating_sub(rows.chars().count() + 2);
            if n == 0 {
                return (shorten(&rows, limit), true);
            }
            (format!("{}\n\n{rows}", shorten(head, n)), true)
        }
    }
}
pub fn caption_is_command(caption: &str) -> bool {
    command_name(caption).is_some()
}
pub fn inline_document_text(
    caption: &str,
    injection: &str,
    inlined: &[bool],
) -> (String, Vec<bool>) {
    if injection.is_empty() || caption_is_command(caption) {
        return (caption.into(), vec![false; inlined.len()]);
    }
    (
        if caption.is_empty() {
            injection.to_owned()
        } else {
            format!("{injection}\n\n{caption}")
        },
        inlined.to_vec(),
    )
}
pub fn typing_refresh_wanted(
    settings: &PlatformSettings,
    event: &MessageEvent,
    heartbeat: bool,
    host: &dyn Dispatch,
) -> bool {
    let m = &event.inbound;
    let chat = m.acl_chat_id.as_deref().unwrap_or(&m.chat_id);
    settings.typing_indicator
        && !heartbeat
        && !m.user_id.is_empty()
        && !chat.is_empty()
        && host.authorized(&m.user_id, m.chat_type, chat)
}
pub fn typing_pause_key<'a>(chat: &'a str, metadata: &'a Value) -> (&'a str, Option<&'a str>) {
    (chat, metadata["thread_id"].as_str())
}
pub fn redact_phone(value: &str) -> String {
    let n = value.chars().count();
    if n == 0 {
        return "<none>".into();
    }
    if n <= 4 {
        return "****".into();
    }
    let k = if n <= 8 { 2 } else { 4 };
    format!(
        "{}****{}",
        value.chars().take(k).collect::<String>(),
        value.chars().skip(n - k).collect::<String>()
    )
}
const FENCE: &str = "\x60\x60\x60";
pub fn text_has_unclosed_fence(text: &str) -> bool {
    text.lines().filter(|s| s.starts_with(FENCE)).count() % 2 != 0
}
pub fn is_fence_atom(text: &str) -> bool {
    text.trim_start().starts_with(FENCE)
}
fn pipe_row(s: &str) -> bool {
    s.trim().starts_with('|') && s.trim().ends_with('|')
}
pub fn text_ends_with_table_row(text: &str) -> bool {
    text.trim_end().lines().next_back().is_some_and(pipe_row)
}
pub fn is_table_atom(text: &str) -> bool {
    text.lines().next().is_some_and(pipe_row)
}
pub fn fence_state_after(text: &str, mut current: Option<String>) -> Option<String> {
    for line in text.lines() {
        if let Some(tag) = line.trim().strip_prefix(FENCE) {
            current = if current.is_some() {
                None
            } else {
                Some(tag.split_whitespace().next().unwrap_or("").into())
            };
        }
    }
    current
}
pub fn greedy_pack_blocks(blocks: &[String], limit: usize, sep: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    for block in blocks {
        if !current.is_empty()
            && current.chars().count() + sep.chars().count() + block.chars().count() > limit
        {
            result.push(std::mem::take(&mut current))
        }
        if block.chars().count() > limit {
            result.extend(chunk_markdown_message(block, limit, None));
            continue;
        }
        if !current.is_empty() {
            current.push_str(sep)
        }
        current.push_str(block);
    }
    if !current.is_empty() {
        result.push(current)
    }
    result
}
pub fn media_upload_seconds(paths: &[PathBuf]) -> f64 {
    paths
        .iter()
        .filter_map(|p| p.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len() as f64)
        .sum::<f64>()
        / 131072.0
}
pub fn scaled_upload_deadline(deadline: f64, upload: f64) -> f64 {
    if upload > 0.0 {
        deadline.max((deadline + 1.5 * upload).min(3600.0))
    } else {
        deadline
    }
}
pub fn reply_file_parts(mut text: &str, limit: usize) -> Result<Vec<Vec<u8>>, &'static str> {
    if limit == 0 {
        return Err("empty byte budget");
    }
    let mut parts = vec![];
    while text.len() > limit {
        let mut cut = text.as_bytes()[..limit]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |n| n + 1);
        if cut == 0 || cut < limit / 2 {
            cut = limit;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1
            }
        }
        if cut == 0 {
            return Err("byte budget too small for character");
        }
        parts.push(text.as_bytes()[..cut].to_vec());
        text = &text[cut..];
    }
    if !text.is_empty() || parts.is_empty() {
        parts.push(text.as_bytes().to_vec())
    }
    Ok(parts)
}
pub fn append_text(existing: &str, new: &str) -> String {
    if existing.is_empty() {
        new.to_owned()
    } else {
        format!("{existing}\n{new}")
    }
}

crate::native::patterns::compiled!(MD_LINK_PATTERN, r#"\[([^\]]+)\]\(([^\)]+)\)"#);

crate::native::patterns::compiled!(HTTP_TARGET_PATTERN, r#"(?i)\A(?:https?://)"#);

crate::native::patterns::compiled!(NEWLINE_SQUEEZE_PATTERN, r#"\n{3,}"#);

crate::native::patterns::compiled!(
    TABLE_SEPARATOR_PATTERN,
    r#"\A(?:^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*){1,}\|?\s*$)"#
);

crate::native::inputs::fields! {
    Kwargs {
        timeout,
    }
}

pub const AIOHTTP_MAX_REDIRECTS: usize = 10;
pub const MIN_MEDIA_UPLOAD_RATE: usize = 128 * 1024;
pub const MEDIA_UPLOAD_DEADLINE_MAX: f64 = 3600.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        ambiguous,
    }
}

crate::native::inputs::required! {
    Kwargs {
        limits,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        limits ["limits"],
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_event_hooks remove ["event_hooks"] => null,
        setdefault_follow_redirects insert ["follow_redirects"] => true,
    }
}

crate::native::inputs::assign! {
    Hooks {
        set_response ["response"],
    }
    Kwargs {
        set_limits ["limits"],
    }
}
