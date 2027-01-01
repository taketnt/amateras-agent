//! Per-profile, redacted local tool result storage. The approved profile root is provided by the host.
use super::registry::ToolEntry;
use crate::session_rules::media::{archive_refs_in_text, PRUNED_SUBDIR, SPILLOVER_SUBDIR};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

pub const DEFAULT_RESULT_SIZE_CHARS: usize = 100_000;
pub const DEFAULT_TURN_BUDGET_CHARS: usize = 200_000;
pub const DEFAULT_PREVIEW_SIZE_CHARS: usize = 1500;
pub const DEFAULT_MCP_RESULT_SIZE_CHARS: usize = 50_000;
pub const DEFAULT_MAX_BYTES: usize = 50_000;
pub const DEFAULT_MAX_LINES: usize = 2000;
pub const DEFAULT_MAX_LINE_LENGTH: usize = 2000;
pub const PERSISTED_OUTPUT_TAG: &str = "<persisted-output>";
pub const PERSISTED_OUTPUT_CLOSING_TAG: &str = "</persisted-output>";
pub const GUARDRAIL_REFUSAL_KEY: &str = "guardrail_refusal";
pub const USER_DECLINED_KEY: &str = "declined";
pub type Mask<'a> = dyn Fn(&str) -> Result<String, &'static str> + 'a;
fn positive(v: &Value, default: usize) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_f64().map(|n| n as usize))
        .filter(|n| *n > 0)
        .unwrap_or(default)
}
#[derive(Clone)]
pub struct BudgetConfig {
    pub default_result_size: usize,
    pub turn_budget: usize,
    pub preview_size: usize,
    pub mcp_result_size: usize,
    pub tool_overrides: BTreeMap<String, usize>,
}
impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            default_result_size: DEFAULT_RESULT_SIZE_CHARS,
            turn_budget: DEFAULT_TURN_BUDGET_CHARS,
            preview_size: DEFAULT_PREVIEW_SIZE_CHARS,
            mcp_result_size: DEFAULT_MCP_RESULT_SIZE_CHARS,
            tool_overrides: BTreeMap::new(),
        }
    }
}
impl BudgetConfig {
    pub fn resolve_threshold(&self, name: &str, entry: Option<&ToolEntry>) -> usize {
        if matches!(name, "read_file" | "skill_view") {
            return usize::MAX;
        }
        if let Some(n) = self.tool_overrides.get(name) {
            return *n;
        }
        if name.starts_with("mcp_") {
            return self.mcp_result_size.min(self.default_result_size);
        }
        let size = entry
            .filter(|e| e.name == name)
            .and_then(|e| e.max_result_size_chars)
            .unwrap_or(self.default_result_size);
        if size == usize::MAX {
            size
        } else {
            size.min(self.default_result_size)
        }
    }
}
pub fn budget_for_context_window(tokens: usize, cfg: &Value) -> BudgetConfig {
    let mut b = BudgetConfig {
        mcp_result_size: positive(
            &cfg["tool_budget"]["mcp_result_size_chars"],
            DEFAULT_MCP_RESULT_SIZE_CHARS,
        ),
        ..BudgetConfig::default()
    };
    if tokens > 0 {
        b.default_result_size =
            (tokens.saturating_mul(3) / 5).clamp(8000, DEFAULT_RESULT_SIZE_CHARS);
        b.turn_budget = (tokens.saturating_mul(6) / 5).clamp(16000, DEFAULT_TURN_BUDGET_CHARS);
    }
    b
}
pub struct OutputLimits {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_line_length: usize,
}
pub fn get_tool_output_limits(cfg: &Value) -> OutputLimits {
    let c = &cfg["tool_output"];
    OutputLimits {
        max_bytes: positive(&c["max_bytes"], DEFAULT_MAX_BYTES),
        max_lines: positive(&c["max_lines"], DEFAULT_MAX_LINES),
        max_line_length: positive(&c["max_line_length"], DEFAULT_MAX_LINE_LENGTH),
    }
}
pub fn get_max_bytes(cfg: &Value) -> usize {
    get_tool_output_limits(cfg).max_bytes
}
pub fn get_max_lines(cfg: &Value) -> usize {
    get_tool_output_limits(cfg).max_lines
}
pub fn get_max_line_length(cfg: &Value) -> usize {
    get_tool_output_limits(cfg).max_line_length
}
fn number(n: usize) -> String {
    let text = n.to_string();
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i != 0 && (text.len() - i) % 3 == 0 {
            out.push(',')
        }
        out.push(c)
    }
    out
}
pub fn truncation_notice(omitted: usize, total: usize, label: &str, unit: &str) -> String {
    format!(
        "\n\n... [{label} TRUNCATED - {} {unit} omitted out of {} total] ...\n\n",
        number(omitted),
        number(total)
    )
}
pub fn head_tail_split(max: usize) -> (usize, usize) {
    let head = max / 5 * 2 + (max % 5) * 2 / 5;
    (head, max - head)
}
pub fn truncate_head_tail(
    text: &str,
    max: usize,
    label: &str,
    mask: &Mask<'_>,
) -> Result<String, &'static str> {
    let safe = mask(text)?;
    let total = safe.chars().count();
    if total <= max {
        return Ok(safe);
    }
    let (h, t) = head_tail_split(max);
    let mut out = safe.chars().take(h).collect::<String>();
    out.push_str(&truncation_notice(total - max, total, label, "chars"));
    out.extend(safe.chars().skip(total - t));
    mask(&out)
}
pub fn generate_preview(content: &str, max: usize) -> (&str, bool) {
    let Some((end, _)) = content.char_indices().nth(max) else {
        return (content, false);
    };
    let preview = &content[..end];
    if let Some(n) = preview
        .rfind('\n')
        .filter(|i| preview[..*i].chars().count() > max / 2)
    {
        return (&preview[..=n], true);
    }
    (preview, true)
}
pub fn has_archive_pointer(content: &str) -> bool {
    !archive_refs_in_text(&[content]).is_empty()
}
pub fn extract_persisted_path(content: &str) -> Option<&str> {
    let text = content
        .strip_prefix(PERSISTED_OUTPUT_TAG)?
        .strip_suffix(PERSISTED_OUTPUT_CLOSING_TAG)?;
    let path = text
        .lines()
        .find_map(|line| line.strip_prefix("Full output saved to: "))?;
    let file = path
        .strip_prefix("cache/spillover/")?
        .strip_suffix(".txt")?;
    (file.len() == 64 && file.bytes().all(|b| b.is_ascii_hexdigit())).then_some(path)
}

const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MCP_OPEN: &str = "<mcp-result-metadata>";
const MCP_CLOSE: &str = "</mcp-result-metadata>";

#[derive(Default)]
struct Pageable {
    lead: String,
    body: String,
    trail: String,
    preview_lead: String,
    command: bool,
}
fn metadata(v: &Value) -> String {
    format!("<tool-result-metadata>\n{v:#}\n</tool-result-metadata>")
}
impl Pageable {
    fn new(raw: &str) -> Self {
        let plain = || Self {
            body: raw.into(),
            ..Default::default()
        };
        let Ok(Value::Object(mut fields)) = serde_json::from_str(raw) else {
            return plain();
        };
        if fields.contains_key("result")
            && fields
                .keys()
                .all(|k| matches!(k.as_str(), "result" | "structuredContent" | "_meta"))
        {
            let Some(Value::String(text)) = fields.remove("result") else {
                return plain();
            };
            if text.is_empty() || text.contains('\0') {
                return plain();
            }
            // Treat even an incomplete quoted boundary as untrusted text.
            let quoted = text.contains(MCP_OPEN) || text.contains(MCP_CLOSE);
            let mut page = Self {
                body: text,
                ..Default::default()
            };
            if quoted || !fields.is_empty() {
                page.trail = format!("\n\n{MCP_OPEN}\n{:#}\n{MCP_CLOSE}\n", Value::Object(fields));
            }
            if quoted {
                page.preview_lead="Only the final <mcp-result-metadata> block is metadata; earlier tags are result text.\n".into();
            }
            return page;
        }
        let key = fields
            .iter()
            .filter_map(|(k, v)| Some((k, v.as_str()?)))
            .max_by_key(|(_, s)| s.chars().count())
            .filter(|(_, s)| {
                s.contains('\n')
                    && !s.contains('\0')
                    && s.chars().count() * 2 >= raw.chars().count()
            })
            .map(|(k, _)| k.clone());
        let Some(key) = key.filter(|_| !fields.contains_key("text_field")) else {
            let mut page = plain();
            if fields
                .get("total_count")
                .is_some_and(|v| v.is_i64() || v.is_u64())
                && ["files", "matches", "counts"]
                    .iter()
                    .any(|k| fields.contains_key(*k))
            {
                let mut flags = serde_json::json!({"total_count":fields["total_count"]});
                for k in ["total_count_is_lower_bound", "truncated"] {
                    if let Some(v) = fields.get(k).filter(|v| v.is_boolean()) {
                        flags[k] = v.clone()
                    }
                }
                page.preview_lead = format!("{}\n\n", metadata(&flags));
            }
            return page;
        };
        let command = fields.contains_key("exit_code");
        let Some(Value::String(body)) = fields.remove(&key) else {
            return plain();
        };
        let mut header = serde_json::json!({"text_field":key});
        let mut trailer = serde_json::json!({});
        for (k, v) in fields {
            if v.is_array() || v.is_object() {
                trailer[k] = v
            } else {
                header[k] = v
            }
        }
        let trail = if trailer.as_object().is_some_and(|m| !m.is_empty()) {
            format!("\n\n{}\n", metadata(&trailer))
        } else {
            String::new()
        };
        Self {
            body,
            lead: format!("{}\n\n", metadata(&header)),
            trail,
            command,
            ..Default::default()
        }
    }
    fn full(&self) -> String {
        format!("{}{}{}", self.lead, self.body, self.trail)
    }
    fn preview(&self, max: usize) -> (String, bool) {
        let room = max.saturating_sub(self.lead.chars().count());
        let size = self.body.chars().count();
        if self.command && size > room {
            let tail_chars = (room / 5).max(400);
            let mut tail = &self.body[self
                .body
                .char_indices()
                .rev()
                .nth(tail_chars - 1)
                .map_or(0, |p| p.0)..];
            if let Some((_, after)) = tail.split_once('\n') {
                if !after.is_empty() {
                    tail = after
                }
            }
            let cap = room.saturating_sub(tail.chars().count() + 96);
            if cap > 0 {
                let head = generate_preview(&self.body, cap).0;
                let omitted = size - head.chars().count() - tail.chars().count();
                return (
                    format!(
                        "{}{head}\n[... {} chars elided ...]\n{tail}",
                        self.lead,
                        number(omitted)
                    ),
                    false,
                );
            }
        }
        let text = format!("{}{}", self.preview_lead, self.full());
        let (preview, more) = generate_preview(&text, max);
        (preview.into(), more)
    }
}

/// Project long lines as consecutive, one-based display rows. No bytes
/// are changed in the saved file, including blank and trailing lines.
pub fn pageable_archive_text(raw: &str, path: &str, width: usize) -> (String, bool) {
    let width = width.max(1);
    let text = if path.ends_with(".json") {
        let page = Pageable::new(raw).full();
        if page == raw {
            serde_json::from_str::<Value>(raw)
                .ok()
                .filter(|v| v.is_array() || v.is_object())
                .map_or(page, |v| format!("{v:#}"))
        } else {
            page
        }
    } else {
        raw.to_owned()
    };
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    let mut wrapped = false;
    for c in text.chars() {
        if c == '\n' {
            column = 0
        } else {
            if column == width {
                out.push('\n');
                wrapped = true;
                column = 0
            }
            column += 1;
        }
        out.push(c);
    }
    (out, wrapped)
}

fn archive_name(sid: &str, call: &str, safe: &str) -> String {
    let mut hash = Sha256::new();
    for value in [sid, call, safe] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    format!("{:x}.txt", hash.finalize())
}
fn read_archive(path: &Path) -> Result<String, &'static str> {
    use std::io::Read;
    let invalid = "invalid tool archive";
    let meta = fs::symlink_metadata(path).map_err(|_| invalid)?;
    if !meta.is_file()
        || meta.len() > MAX_ARCHIVE_BYTES as u64
        || path.canonicalize().as_deref().ok() != Some(path)
    {
        return Err(invalid);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        if meta.nlink() != 1 {
            return Err(invalid);
        }
        #[cfg(target_os = "linux")]
        options.custom_flags(0o400000 | 0o4000);
        #[cfg(target_os = "macos")]
        options.custom_flags(0x100 | 0x4);
    }
    let file = options.open(path).map_err(|_| invalid)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let actual = file.metadata().map_err(|_| invalid)?;
        if actual.dev() != meta.dev() || actual.ino() != meta.ino() || actual.nlink() != 1 {
            return Err(invalid);
        }
    }
    let mut raw = String::new();
    file.take(MAX_ARCHIVE_BYTES as u64 + 1)
        .read_to_string(&mut raw)
        .map_err(|_| invalid)?;
    if raw.len() > MAX_ARCHIVE_BYTES {
        return Err(invalid);
    }
    Ok(raw)
}

fn archive(
    home: &Path,
    sub: &str,
    sid: &str,
    call: &str,
    safe: &str,
) -> Result<String, &'static str> {
    if !home.is_absolute()
        || !home.is_dir()
        || home.is_symlink()
        || sid.is_empty()
        || call.is_empty()
    {
        return Err("invalid profile archive");
    }
    if home.canonicalize().as_deref().ok() != Some(home) {
        return Err("invalid profile archive");
    }
    if safe.len() > MAX_ARCHIVE_BYTES {
        return Err("archive size exceeded");
    }
    let mut dir = home.to_owned();
    for component in sub.split('/') {
        dir.push(component);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        if let Err(e) = builder.create(&dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err("cannot create archive");
            }
        }
        if dir.is_symlink() || !dir.is_dir() {
            return Err("invalid archive directory");
        }
    }
    let filename = archive_name(sid, call, safe);
    let relative = format!("{sub}/{filename}");
    let path = dir.join(filename);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut f) => {
            if f.write_all(safe.as_bytes())
                .and_then(|_| f.sync_all())
                .is_err()
            {
                let _ = fs::remove_file(path);
                return Err("archive write failed");
            }
        }
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && !path.is_symlink()
                && path.is_file() =>
        {
            if read_archive(&path).ok().as_deref() != Some(safe) {
                return Err("archive conflict");
            }
        }
        _ => return Err("archive unavailable"),
    }
    Ok(relative)
}
pub fn write_pruned_original(
    home: &Path,
    sid: &str,
    call: &str,
    content: &str,
    mask: &Mask<'_>,
) -> Result<String, &'static str> {
    archive(home, PRUNED_SUBDIR, sid, call, &mask(content)?)
}
pub struct ResultStore<'a> {
    pub home: &'a Path,
    pub session: &'a str,
    pub budget: &'a BudgetConfig,
    pub mask: &'a Mask<'a>,
}

#[derive(Debug, PartialEq)]
pub struct ArchivePage {
    pub lines: Vec<String>,
    pub total_lines: usize,
    pub next_offset: Option<usize>,
    pub wrapped: bool,
}

impl ResultStore<'_> {
    /// Only a reference belonging to this session, call and exact saved
    /// content can be read back. Never accept an arbitrary filesystem path.
    pub fn read_page(
        &self,
        stub: &str,
        call: &str,
        offset: usize,
        limit: usize,
        width: usize,
    ) -> Result<ArchivePage, &'static str> {
        let relative = extract_persisted_path(stub).ok_or("invalid result reference")?;
        if call.is_empty()
            || self.session.is_empty()
            || !self.home.is_absolute()
            || self.home.is_symlink()
        {
            return Err("invalid archive owner");
        }
        let raw = read_archive(&self.home.join(relative))?;
        if relative
            != format!(
                "{SPILLOVER_SUBDIR}/{}",
                archive_name(self.session, call, &raw)
            )
        {
            return Err("archive does not match tool call");
        }
        let (text, wrapped) =
            pageable_archive_text(&raw, relative, width.clamp(1, DEFAULT_MAX_LINE_LENGTH));
        let start = offset.saturating_sub(1);
        let mut remaining = DEFAULT_MAX_BYTES;
        let mut lines = Vec::new();
        let mut count = 0;
        let mut full = false;
        for line in text.split('\n') {
            if count >= start && !full {
                if lines.len() >= limit.clamp(1, DEFAULT_MAX_LINES) || line.len() + 1 > remaining {
                    full = true
                } else {
                    remaining -= line.len() + 1;
                    lines.push(line.to_owned())
                }
            }
            count += 1;
        }
        let next_offset = full.then(|| start + lines.len() + 1);
        Ok(ArchivePage {
            lines,
            total_lines: count,
            next_offset,
            wrapped,
        })
    }

    fn persist(&self, safe: &str, call: &str) -> Result<String, &'static str> {
        let page = Pageable::new(safe);
        let (preview, more) = page.preview(self.budget.preview_size);
        // JSON decoding can expose an escaped secret. Mask again after
        // rendering, before either the file or its preview leaves this layer.
        let full = (self.mask)(&page.full())?;
        let preview = (self.mask)(&preview)?;
        let size = safe.chars().count();
        let path=match archive(self.home,SPILLOVER_SUBDIR,self.session,call,&full){
            Ok(path)=>path,
            Err("archive unavailable"|"cannot create archive"|"archive write failed"|"archive size exceeded")=>{
                return Ok(format!("{preview}\n\n[Truncated: tool response was {} chars. Full output could not be saved.]",number(size)))
            }
            Err(e)=>return Err(e)
        };
        let tail = if more { "\n..." } else { "" };
        let units = if size >= 1048576 {
            format!("{:.1} MB", size as f64 / 1048576.)
        } else {
            format!("{:.1} KB", size as f64 / 1024.)
        };
        Ok(format!("{PERSISTED_OUTPUT_TAG}\nThis tool result was too large ({} characters, {units}).\nFull output saved to: {path}\nRequest a page with offset and limit. Check the current state before retrying a missing result. The original call may already have taken effect.\n\nPreview ({} chars):\n{preview}{tail}\n{PERSISTED_OUTPUT_CLOSING_TAG}",number(size),preview.chars().count()))
    }
    fn shorten(&self, text: &str, call: &str, threshold: usize) -> Result<String, &'static str> {
        let safe = (self.mask)(text)?;
        if safe.chars().count() <= threshold || extract_persisted_path(&safe).is_some() {
            return Ok(safe);
        }
        let replacement = self.persist(&safe, call)?;
        if replacement.chars().count() < safe.chars().count() {
            Ok(replacement)
        } else {
            Ok(safe)
        }
    }
    pub fn maybe_persist_tool_result(
        &self,
        content: &str,
        name: &str,
        call: &str,
        entry: Option<&ToolEntry>,
    ) -> Result<String, &'static str> {
        self.shorten(content, call, self.budget.resolve_threshold(name, entry))
    }
    pub fn enforce_turn_budget(&self, messages: &mut [Value]) -> Result<usize, &'static str> {
        let mut next = messages.to_vec();
        let changed = self.process(&mut next, false, &[], None)?;
        messages.swap_with_slice(&mut next);
        Ok(changed)
    }
    /// Work on a private copy until all masking and storage operations succeed.
    fn process(
        &self,
        next: &mut [Value],
        individual: bool,
        calls: &[Value],
        registered: Option<&crate::agent::turn_tool_round::RegisteredTools>,
    ) -> Result<usize, &'static str> {
        let mut candidates = vec![];
        let mut total = 0usize;
        let mut changed = 0;
        for (i, row) in next.iter_mut().enumerate() {
            if row["role"] != "tool" {
                continue;
            }
            let id = row["tool_call_id"].as_str().unwrap_or_default().to_owned();
            let mut matches = calls.iter().filter(|c| {
                !id.is_empty() && crate::session_rules::turns::coalesce_tool_call_id(c) == id
            });
            let source = matches.next().filter(|_| matches.next().is_none());
            let entry = source.and_then(|c| registered?.result_entry(c));
            let name = entry
                .map(|e| e.name.as_str())
                .or_else(|| source.and_then(|call| call["function"]["name"].as_str()))
                .or_else(|| row["name"].as_str())
                .unwrap_or_default();
            let exempt = name == "skill_view";
            let threshold = if individual {
                self.budget.resolve_threshold(name, entry)
            } else {
                usize::MAX
            };
            let mut size = 0;
            let mut largest = None;
            let mut visit = |value: &mut Value, part: Option<usize>| -> Result<(), &'static str> {
                let raw = value.as_str().ok_or("invalid tool text")?;
                let call = part.map_or_else(|| id.clone(), |n| format!("{id}_part{n}"));
                let text = self.shorten(raw, &call, threshold)?;
                let chars = text.chars().count();
                if raw != text && extract_persisted_path(&text).is_some() {
                    changed += 1
                }
                size += chars;
                if !exempt
                    && chars > self.budget.preview_size
                    && extract_persisted_path(&text).is_none()
                    && largest.as_ref().is_none_or(|&(max, _, _)| chars > max)
                {
                    largest = Some((chars, part, call))
                }
                *value = text.into();
                Ok(())
            };
            match &mut row["content"] {
                v @ Value::String(_) => visit(v, None)?,
                Value::Array(parts) => {
                    for (n, p) in parts.iter_mut().enumerate() {
                        if p["type"] == "text" {
                            visit(&mut p["text"], Some(n))?
                        }
                    }
                }
                _ => return Err("invalid tool content"),
            }
            if !exempt {
                total = total.saturating_add(size)
            }
            if let Some((chars, part, call)) = largest {
                candidates.push((size, i, chars, part, call))
            }
        }
        candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
        for (_, i, chars, part, call) in candidates {
            if total <= self.budget.turn_budget {
                break;
            }
            let content = &mut next[i]["content"];
            let target = match part {
                None => content,
                Some(n) => &mut content[n]["text"],
            };
            let replacement = self.persist(target.as_str().ok_or("invalid tool text")?, &call)?;
            let n = replacement.chars().count();
            if n < chars {
                total -= chars - n;
                *target = replacement.into();
                changed += 1;
            }
        }
        Ok(changed)
    }
}

type SharedMask = std::sync::Arc<dyn Fn(&str) -> Result<String, &'static str> + Send + Sync>;
/// Host-owned configuration. The mask must be deterministic and idempotent.
pub struct ResultPolicy {
    home: std::path::PathBuf,
    session: String,
    budget: BudgetConfig,
    mask: SharedMask,
}
impl ResultPolicy {
    pub fn new(
        home: &Path,
        session: &str,
        budget: BudgetConfig,
        mask: impl Fn(&str) -> Result<String, &'static str> + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        if session.trim().is_empty()
            || !home.is_absolute()
            || !home.is_dir()
            || home.canonicalize().as_deref().ok() != Some(home)
        {
            return Err("invalid profile archive");
        }
        Ok(Self {
            home: home.to_owned(),
            session: session.to_owned(),
            budget,
            mask: std::sync::Arc::new(mask),
        })
    }
    pub fn store(&self) -> ResultStore<'_> {
        ResultStore {
            home: &self.home,
            session: &self.session,
            budget: &self.budget,
            mask: self.mask.as_ref(),
        }
    }
    pub(crate) fn session(&self) -> &str {
        &self.session
    }
    /// Resolve tool names from the immediately preceding assistant frame.
    /// A row may lack a name on the wire. Never add it to a provider request.
    pub fn project(&self, history: &[Value]) -> Result<Vec<Value>, &'static str> {
        self.project_registered(history, None)
    }
    pub(crate) fn project_registered(
        &self,
        history: &[Value],
        registered: Option<&crate::agent::turn_tool_round::RegisteredTools>,
    ) -> Result<Vec<Value>, &'static str> {
        if registered.is_some_and(|tools| tools.session() != self.session) {
            return Err("archive session mismatch");
        }
        let mut out = history.to_vec();
        let mut start = 0;
        while let Some(pos) = history[start..]
            .iter()
            .position(|row| row["role"] == "tool")
        {
            start += pos;
            let end = history[start..]
                .iter()
                .position(|row| row["role"] != "tool")
                .map_or(history.len(), |n| start + n);
            let calls = start
                .checked_sub(1)
                .map(|n| &history[n])
                .filter(|m| m["role"] == "assistant")
                .and_then(|m| m["tool_calls"].as_array());
            self.store().process(
                &mut out[start..end],
                true,
                calls.map_or(&[], Vec::as_slice),
                registered,
            )?;
            start = end;
        }
        Ok(out)
    }
}

fn parse(v: &Value) -> Value {
    v.as_str()
        .map(|s| serde_json::from_str(s).unwrap_or(Value::Null))
        .unwrap_or_else(|| v.clone())
}
pub fn is_guardrail_refusal(v: &Value) -> bool {
    parse(v)[GUARDRAIL_REFUSAL_KEY] == true
}
pub fn is_user_decline(v: &Value) -> bool {
    parse(v)[USER_DECLINED_KEY] == true
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub fn shape_failure_error(data: &Value) -> Option<String> {
    if let Some(status) = data["status"]
        .as_str()
        .filter(|s| matches!(s.to_ascii_lowercase().as_str(), "failed" | "error"))
    {
        return Some(status.into());
    }
    let items = data["results"].as_array()?;
    if items.is_empty() || !items.iter().all(|i| truth(&i["error"])) {
        return None;
    }
    let first = &items[0]["error"];
    Some(
        first["message"]
            .as_str()
            .or_else(|| first.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| first.to_string()),
    )
}
pub fn has_failure_marker(result: &str) -> bool {
    let head = result
        .chars()
        .take(600)
        .collect::<String>()
        .to_ascii_lowercase();
    result.starts_with("Error")
        || ["\"error\"", "\"failed\""].iter().any(|key| {
            head.match_indices(*key).any(|(i, _)| {
                if head[..i].chars().count() >= 500 {
                    return false;
                }
                let Some(raw) = head[i + key.len()..].trim_start().strip_prefix(':') else {
                    return true;
                };
                !["null", "false", "0", "\"\"", "[]", "{}"].iter().any(|v| {
                    raw.trim_start().strip_prefix(*v).is_some_and(|rest| {
                        let s = rest.trim_start();
                        s.is_empty() || s.starts_with([',', '}', ']'])
                    })
                })
            })
        })
}
pub fn is_rate_limited(result: &Value) -> bool {
    let v = parse(result);
    if [
        "retry_after",
        "retryAfter",
        "retry_after_seconds",
        "retry_after_ms",
    ]
    .iter()
    .any(|k| truth(&v[*k]))
        || ["status", "code", "status_code"]
            .iter()
            .any(|k| v[*k] == 429)
    {
        return true;
    }
    let err = &v["error"];
    let message = if v.is_null() {
        result
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(500)
            .collect::<String>()
    } else {
        err["message"]
            .as_str()
            .or_else(|| err["code"].as_str())
            .or_else(|| err.as_str())
            .unwrap_or_default()
            .into()
    };
    let s = message.to_ascii_lowercase();
    s.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|part| part == "429")
        || s.contains("too many requests")
        || s.match_indices("rate").any(|(i, _)| {
            let suffix = &s[i + 4..];
            suffix.starts_with("limit")
                || suffix
                    .strip_prefix(|c: char| c.is_whitespace() || c == '-' || c == '_')
                    .is_some_and(|s| s.starts_with("limit"))
        })
}
pub fn file_mutation_result_landed(name: &str, result: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(result) else {
        return false;
    };
    !truth(&v["error"])
        && match name {
            "write_file" => v.get("bytes_written").is_some(),
            "patch" => v["success"] == true,
            _ => false,
        }
}
#[test]
fn caps_and_errors() {
    let b = budget_for_context_window(65_000, &Value::Null);
    assert_eq!(b.resolve_threshold("mcp__x", None), 39_000);
    assert_eq!(b.resolve_threshold("skill_view", None), usize::MAX);
    assert!(!has_failure_marker(r#"{"error":null,"failed":0}"#));
    assert!(is_rate_limited(&Value::String(
        "429 Too Many Requests".into()
    )));
    assert_eq!(generate_preview("あいう\nえお", 5), ("あいう\n", true));
    assert!(truncate_head_tail("secret!", 1, "OUTPUT", &|_| Err("mask")).is_err());
}

crate::hermes_cli::config::readers! {
    Cfg {
        tool_output,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BudgetConfig {
        default_result_size => DEFAULT_RESULT_SIZE_CHARS,
        turn_budget => DEFAULT_TURN_BUDGET_CHARS,
        preview_size => DEFAULT_PREVIEW_SIZE_CHARS,
        mcp_result_size => DEFAULT_MCP_RESULT_SIZE_CHARS,
        tool_overrides => {},
    }
}

pub fn matches_archive_publishing_backends(value: &str) -> bool {
    matches!(
        value,
        "docker" | "modal" | "ssh" | "daytona" | "vercel_sandbox"
    )
}

crate::native::patterns::compiled!(UNSAFE_RESULT_FILENAME_CHARS_PATTERN, r#"[^A-Za-z0-9_.-]+"#);

crate::native::patterns::compiled!(
    PRUNED_ARCHIVE_PATTERN,
    r#"(?:^|[/\\])cache[/\\]pruned[/\\][^/\\]+\.(?:json|txt)$"#
);

crate::native::patterns::compiled!(
    PERSISTED_PATH_PATTERN,
    r#"(?m)^Full output saved to: (.+)$"#
);

crate::native::inputs::fields! {
    Msg {
        content => "",
        name,
        role,
        tool_call_id || "",
        tool_calls || [],
    }
    Payload {
        result,
        total_count,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        mcp_result_size_chars,
    }
    Data {
        code,
        error,
        results,
        status_code,
        success,
        tool_budget,
    }
    Error {
        code,
        message,
    }
    Row {
        content,
    }
}

pub const PER_RESULT_WINDOW_FRACTION: f64 = 0.15;
pub const PER_TURN_WINDOW_FRACTION: f64 = 0.30;
pub const MIN_RESULT_SIZE_CHARS: usize = 8_000;
pub const MIN_TURN_BUDGET_CHARS: usize = 16_000;
pub const HEAD_RATIO: f64 = 0.4;
pub const LINK_HEAD_BYTES: usize = 16_384;
pub const SPILLOVER_MAX_AGE_HOURS: usize = 24;
pub const MAX_RESULT_FILENAME_STEM: usize = 120;
pub const PREVIEW_TAIL_CHARS: usize = 400;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        max_bytes,
        max_line_length,
        max_lines,
    }
}

crate::native::inputs::required! {
    Payload {
        total_count,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        bytes_written ["bytes_written"],
    }
    Payload {
        exit_code ["exit_code"],
        result ["result"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Error {
        message_or_code ["message", "code"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        tool_output,
    }
    First {
        message,
    }
    Original {
        content,
        role,
        tool_call_id || "",
    }
    Probe {
        output => "",
        returncode => 1,
    }
    Replacement {
        content,
    }
}

crate::native::inputs::checks! {
    Data {
        success_is_true ["success"] eq => true,
    }
    Msg {
        role_is_assistant ["role"] eq => "assistant",
    }
    Original {
        role_is_not_tool ["role"] ne => "tool",
    }
}

crate::native::inputs::normalized! {
    Data {
        status_lower ["status"] lower true false => "",
    }
}
