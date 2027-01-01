//! Explicit, local Claude Code and Codex JSONL import. No harness is started.
use crate::session_rules::{
    imports::validate_import_payload,
    session_ids::{new_session_id, DEFAULT_HEX_LEN},
};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const MAX_LOG_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Claude,
    Codex,
}

impl Source {
    pub fn parse(source: &str) -> Result<Self, &'static str> {
        match source
            .trim()
            .trim_start_matches('@')
            .to_ascii_lowercase()
            .as_str()
        {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            _ => Err("unknown session source"),
        }
    }
    pub fn infer(path: &Path) -> Option<Self> {
        let path = path.to_string_lossy().replace('\\', "/");
        if path.contains("/.codex/") || path.rsplit('/').next()?.starts_with("rollout-") {
            Some(Self::Codex)
        } else if path.contains("/.claude/") || path.ends_with(".jsonl") && path.contains("claude")
        {
            Some(Self::Claude)
        } else {
            None
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex CLI",
        }
    }
    pub fn db_name(self) -> &'static str {
        match self {
            Self::Claude => "claude-code",
            Self::Codex => "codex-cli",
        }
    }
    pub fn default_root(self, home: &Path, configured: Option<&Path>) -> PathBuf {
        let (base, folder) = match self {
            Self::Claude => (".claude", "projects"),
            Self::Codex => (".codex", "sessions"),
        };
        let root = configured
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(
                || home.join(base),
                |path| {
                    path.strip_prefix("~")
                        .map_or_else(|_| path.to_owned(), |p| home.join(p))
                },
            );
        root.join(folder)
    }
}

fn wrapper(text: &str) -> bool {
    let lower = text.trim_start().to_ascii_lowercase();
    let Some(tag) = lower.strip_prefix('<') else {
        return false;
    };
    [
        "user_instructions",
        "environment_context",
        "recommended_plugins",
        "skills_instructions",
        "permissions_instructions",
        "permissions-instructions",
        "turn_context",
        "command-name",
        "command-message",
        "local-command-stdout",
        "system-reminder",
    ]
    .iter()
    .any(|name| {
        tag.strip_prefix(*name).is_some_and(|rest| {
            rest.chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_')
        })
    })
}

fn tool_label(row: &Value) -> String {
    let name = ["name", "tool"]
        .into_iter()
        .find_map(|key| row[key].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("tool");
    format!("[ran tool: {name}]")
}

fn flatten_blocks(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let text = match b["type"].as_str() {
                Some("text" | "input_text" | "output_text") => b["text"].as_str()?.to_owned(),
                Some("tool_use") => tool_label(b),
                Some("image") => "[image]".into(),
                _ => b.as_str()?.to_owned(),
            };
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[derive(Default)]
struct Transcript {
    cwd: Option<String>,
    title: Option<String>,
    first: Option<String>,
    session: Option<String>,
    turns: Vec<(String, String)>,
}

impl Transcript {
    fn push(&mut self, role: &str, text: &str) {
        let text = text.trim();
        if text.is_empty() || (role == "user" && wrapper(text)) {
            return;
        }
        if role == "user" && self.first.is_none() {
            self.first = text
                .lines()
                .next()
                .map(|s| s.trim().chars().take(120).collect());
        }
        if let Some((last, body)) = self.turns.last_mut() {
            if last.as_str() == role {
                body.push_str("\n\n");
                body.push_str(text);
                return;
            }
        }
        self.turns.push((role.to_owned(), text.to_owned()));
    }

    fn message(&mut self, msg: &Value) {
        if let Some(role @ ("user" | "assistant")) = msg["role"].as_str() {
            self.push(role, &flatten_blocks(&msg["content"]));
        }
    }

    fn finish(mut self) -> Value {
        if self.turns.first().is_some_and(|t| t.0 == "assistant") {
            self.turns.insert(
                0,
                (
                    "user".into(),
                    "(imported conversation begins with an assistant reply)".into(),
                ),
            );
        }
        let turns: Vec<_> = self
            .turns
            .into_iter()
            .map(|(role, content)| json!({"role":role,"content":content}))
            .collect();
        json!({"turns":turns,"cwd":self.cwd,"title_guess":self.title.or(self.first),"session_id":self.session})
    }
}

pub fn parse_json_lines(source: Source, data: &[u8]) -> Result<Value, &'static str> {
    if data.len() as u64 > MAX_LOG_BYTES {
        return Err("log exceeds 32 MiB");
    }
    let mut t = Transcript::default();
    let raw = String::from_utf8_lossy(data);
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let Ok(obj @ Value::Object(_)) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let p = &obj["payload"];
        match (source, obj["type"].as_str()) {
            (Source::Claude, Some("summary")) => {
                if let Some(s) = obj["summary"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    t.title = Some(s.to_owned());
                }
            }
            (Source::Claude, Some("user" | "assistant"))
                if obj["isSidechain"] != true && obj["isMeta"] != true =>
            {
                if t.cwd.is_none() {
                    t.cwd = obj["cwd"].as_str().map(str::to_owned);
                }
                if t.session.is_none() {
                    t.session = obj["sessionId"].as_str().map(str::to_owned);
                }
                t.message(&obj["message"]);
            }
            (Source::Codex, Some("session_meta")) => {
                if let Some(cwd) = p["cwd"].as_str() {
                    t.cwd = Some(cwd.into());
                }
                if let Some(id) = p["session_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| p["id"].as_str())
                {
                    t.session = Some(id.into());
                }
            }
            (Source::Codex, Some("response_item")) => match p["type"].as_str() {
                Some("message") => t.message(p),
                Some("custom_tool_call" | "function_call" | "local_shell_call") => {
                    t.push("assistant", &tool_label(p))
                }
                _ => {}
            },
            _ => {}
        }
    }
    Ok(t.finish())
}

#[derive(Clone)]
pub struct Candidate {
    pub source: Source,
    pub(crate) path: PathBuf,
    pub mtime: f64,
    pub size: u64,
    root: PathBuf,
}

impl Candidate {
    pub fn from_path(source: Source, root: &Path, path: &Path) -> Result<Self, &'static str> {
        let root = root.canonicalize().map_err(|_| "unknown log root")?;
        if !root.is_dir() || path.extension().is_none_or(|e| e != "jsonl") || path.is_symlink() {
            return Err("expected local JSONL file");
        }
        let path = path.canonicalize().map_err(|_| "session log unavailable")?;
        if !path.starts_with(&root) {
            return Err("session path outside selected root");
        }
        let meta = path
            .symlink_metadata()
            .map_err(|_| "session log unavailable")?;
        if !meta.is_file() {
            return Err("not a regular session file");
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        Ok(Self {
            source,
            path,
            mtime,
            size: meta.len(),
            root,
        })
    }

    pub fn parse(&self) -> Result<Value, &'static str> {
        if self.size > MAX_LOG_BYTES {
            return Err("log exceeds 32 MiB");
        }
        let current = Self::from_path(self.source, &self.root, &self.path)?;
        if current.path != self.path || current.mtime != self.mtime || current.size != self.size {
            return Err("log changed, refresh the list");
        }
        let mut buf = Vec::new();
        let file = File::open(&self.path).map_err(|_| "cannot open log")?;
        file.take(MAX_LOG_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "cannot read log")?;
        if buf.len() as u64 != self.size {
            return Err("log changed during read");
        }
        let parsed = parse_json_lines(self.source, &buf)?;
        if parsed["turns"].as_array().is_none_or(Vec::is_empty) {
            return Err("no readable turns");
        }
        Ok(parsed)
    }
}

pub fn walk(source: Source, root: &Path) -> Vec<Candidate> {
    let mut rows = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && (depth == 0 || source == Source::Codex) {
                stack.push((entry.path(), depth + 1));
            } else if kind.is_file()
                && match source {
                    Source::Claude => depth == 1,
                    Source::Codex => entry.file_name().to_string_lossy().starts_with("rollout-"),
                }
            {
                if let Ok(candidate) = Candidate::from_path(source, root, &entry.path()) {
                    rows.push(candidate);
                }
            }
        }
    }
    rows.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
    rows
}

pub fn gather_foreign_sessions(roots: &[(Source, PathBuf)], limit: usize) -> Vec<Value> {
    let mut files: Vec<_> = roots
        .iter()
        .flat_map(|(source, root)| walk(*source, root))
        .collect();
    files.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
    files.into_iter().filter_map(|candidate| {
        let parsed = candidate.parse().ok()?;
        let title = parsed["title_guess"].as_str().map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| candidate.path.file_stem()?.to_str()).unwrap_or("");
        Some(json!({"source":candidate.source.id(),"path":candidate.path,"mtime":candidate.mtime,
            "cwd":parsed["cwd"],"title_guess":parsed["title_guess"],"session_id":parsed["session_id"],
            "label":format!("[{}] {}",candidate.source.label(),title.chars().take(60).collect::<String>()),
            "turn_count":parsed["turns"].as_array()?.len()}))
    }).take(if limit == 0 { usize::MAX } else { limit }).collect()
}

/// All mutations are local, explicitly approved and bound to one profile.
pub trait LocalImport {
    fn authorized(&self, candidate: &Candidate) -> bool;
    fn allow_cwd(&self, path: &Path) -> bool;
    fn mutate(&mut self, params: &Value) -> Result<Value, &'static str>;
}

pub fn import_foreign_session(
    host: &mut impl LocalImport,
    candidate: &Candidate,
) -> Result<String, &'static str> {
    if !host.authorized(candidate) {
        return Err("session import not authorized");
    }
    let parsed = candidate.parse()?;
    let turns = parsed["turns"].as_array().ok_or("missing messages")?;
    let title = turns
        .iter()
        .find(|m| m["role"] == "user")
        .and_then(|m| m["content"].as_str())
        .and_then(|s| s.lines().next())
        .unwrap_or("conversation");
    let title = if title.chars().count() > 60 {
        format!("{}…", title.chars().take(59).collect::<String>())
    } else {
        title.into()
    };
    let cwd = parsed["cwd"].as_str().filter(|p| {
        let path = Path::new(p);
        path.is_absolute() && host.allow_cwd(path) && path.is_dir()
    });
    let sid = new_session_id(None, DEFAULT_HEX_LEN).map_err(|_| "session ID unavailable")?;
    let row = json!({"id":sid,"source":"cli","cwd":cwd,"messages":turns});
    let (_, errors) = validate_import_payload(std::slice::from_ref(&row));
    if !errors.is_empty() {
        return Err("invalid imported transcript");
    }
    let receipt = host.mutate(
        &json!({"session_id":sid,"request_id":format!("import-{sid}"),"expected_revision":0,
        "operation":"import","payload":{"sessions":[row]}}),
    )?;
    if let Some(revision) = receipt["revision"].as_u64() {
        let _ = host.mutate(&json!({"session_id":sid,"request_id":format!("rename-{sid}"),"expected_revision":revision,
            "operation":"rename","payload":{"title":format!("Imported from {}: {title}",candidate.source.label())}}));
    }
    Ok(sid)
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ForeignSession {
        source: String,
        path: std::path::PathBuf,
        mtime: f64,
        cwd: Option<String> => null,
        title_guess: Option<String> => null,
        turn_count: i64 => 0,
        session_id: Option<String> => null,
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
    }
    Payload {
        cwd,
        id,
        name,
        session_id,
        tool || "tool",
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        name || "tool",
        text,
        type_field ["type"],
    }
}

pub const TITLE_MAX: usize = 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        cwd,
    }
}

crate::native::inputs::required! {
    Obj {
        cwd,
        session_id ["sessionId"],
    }
    Parsed {
        cwd,
        session_id,
        title_guess,
        turns,
    }
    Payload {
        cwd,
    }
    Receipt {
        revision,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Obj {
        issidechain_or_ismeta ["isSidechain", "isMeta"],
    }
    Payload {
        name_or_tool ["name", "tool"],
        session_id_or_id ["session_id", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Obj {
        cwd,
        is_meta ["isMeta"],
        is_sidechain ["isSidechain"],
        message,
        payload,
        session_id ["sessionId"],
        summary,
        type_field ["type"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_wrappers_sidechains_and_tool_arguments() {
        let data = br#"{"type":"user","message":{"role":"user","content":"<turn_context>private"}}
{"type":"user","isSidechain":true,"message":{"role":"user","content":"hidden"}}
{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","name":"read","input":"private"}]}}
{"type":"assistant","message":{"role":"assistant","content":"ok"}}
{"type":"summary","summary":"Title"}"#;
        let result = parse_json_lines(Source::Claude, data).unwrap();
        assert_eq!(result["title_guess"], "Title");
        assert_eq!(result["turns"][1]["content"], "[ran tool: read]\n\nok");
        assert!(!result.to_string().contains("private"));
    }

    #[test]
    fn codex_ignores_malformed_and_nonmessage_rows() {
        let data = br#"bad
{"type":"session_meta","payload":{"id":"old"}}
{"type":"response_item","payload":{"type":"message","role":"developer","content":"hidden"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hello"}]}}"#;
        let result = parse_json_lines(Source::Codex, data).unwrap();
        assert_eq!(result["session_id"], "old");
        assert_eq!(result["title_guess"], "hello");
        assert_eq!(result["turns"].as_array().unwrap().len(), 1);
    }
}
