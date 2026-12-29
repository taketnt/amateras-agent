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
    let mut hash = Sha256::new();
    for value in [sid, call, safe] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    let filename = format!("{:x}.txt", hash.finalize());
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
            if fs::read_to_string(path).ok().as_deref() != Some(safe) {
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
impl ResultStore<'_> {
    fn persist(&self, safe: &str, call: &str) -> Result<String, &'static str> {
        let path = archive(self.home, SPILLOVER_SUBDIR, self.session, call, safe)?;
        let (preview, more) = generate_preview(safe, self.budget.preview_size);
        let tail = if more { "\n..." } else { "" };
        let size = safe.chars().count();
        let units = if size >= 1048576 {
            format!("{:.1} MB", size as f64 / 1048576.)
        } else {
            format!("{:.1} KB", size as f64 / 1024.)
        };
        (self.mask)(&format!("{PERSISTED_OUTPUT_TAG}\nThis tool result was too large ({} characters, {units}).\nFull output saved to: {path}\nUse read_file with offset and limit. Check the current state before retrying a missing result. The original call may already have taken effect.\n\nPreview (first {} chars):\n{preview}{tail}\n{PERSISTED_OUTPUT_CLOSING_TAG}",number(size),preview.chars().count()))
    }
    pub fn maybe_persist_tool_result(
        &self,
        content: &str,
        name: &str,
        call: &str,
        entry: Option<&ToolEntry>,
    ) -> Result<String, &'static str> {
        let safe = (self.mask)(content)?;
        if safe.chars().count() <= self.budget.resolve_threshold(name, entry) {
            return Ok(safe);
        }
        self.persist(&safe, call)
    }
    pub fn enforce_turn_budget(&self, messages: &mut [Value]) -> Result<usize, &'static str> {
        let mut next = messages.to_vec();
        let mut candidates = Vec::new();
        let mut total = 0usize;
        for (i, row) in next.iter_mut().enumerate() {
            if row["role"] != "tool" {
                continue;
            }
            let text = row["content"]
                .as_str()
                .ok_or("non-text tool output needs host handling")?;
            let safe = (self.mask)(text)?;
            let size = safe.chars().count();
            total = total.saturating_add(size);
            if size > self.budget.preview_size
                && extract_persisted_path(&safe).is_none()
                && !matches!(row["name"].as_str(), Some("skill_view" | "read_file"))
            {
                candidates.push((size, i));
            }
            row["content"] = safe.into();
        }
        candidates.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
        let mut changed = 0;
        for (size, i) in candidates {
            if total <= self.budget.turn_budget {
                break;
            }
            let row = &mut next[i];
            let replacement = self.persist(
                row["content"].as_str().ok_or("invalid content")?,
                row["tool_call_id"].as_str().ok_or("missing call id")?,
            )?;
            let n = replacement.chars().count();
            if n < size {
                total -= size - n;
                row["content"] = replacement.into();
                changed += 1
            }
        }
        messages.clone_from_slice(&next);
        Ok(changed)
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
