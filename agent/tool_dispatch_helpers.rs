//! Admission planning only. A parallel segment never grants execution permission.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

pub const SERIAL_INTERACTIVE_BARRIER: &str = "interactive_barrier";
pub const SERIAL_UNPARSEABLE_ARGS: &str = "unparseable_args";
pub const SERIAL_EXTENDED_DEADLINE: &str = "extended_deadline";
pub const SERIAL_UNKNOWN_SCOPE: &str = "unknown_scope";
pub const SERIAL_SERVER_OPT_OUT: &str = "server_opt_out";
pub const SERIAL_NOT_PARALLEL_SAFE: &str = "not_parallel_safe";
pub const SERIAL_OVERLAPPING_WRITER: &str = "overlapping_writer";
pub const SERIAL_SINGLETON_RUN: &str = "singleton_run";

#[derive(Default)]
pub struct TerminalPostClaim(Mutex<Claim>);
#[derive(Default)]
struct Claim {
    started: bool,
    abandoned: bool,
    claimed: bool,
}
impl TerminalPostClaim {
    pub fn begin_dispatch(&self) -> bool {
        let Ok(mut c) = self.0.lock() else {
            return false;
        };
        if c.abandoned || c.started {
            return false;
        }
        c.started = true;
        true
    }
    pub fn abandon(&self) -> (bool, bool) {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.abandoned = true;
        (c.started, !std::mem::replace(&mut c.claimed, true))
    }
    pub fn claim(&self) -> bool {
        self.0
            .lock()
            .is_ok_and(|mut c| !std::mem::replace(&mut c.claimed, true))
    }
    pub fn abandoned(&self) -> bool {
        self.0.lock().map_or(true, |c| c.abandoned)
    }
}

pub fn extract_file_mutation_targets(name: &str, args: &Value) -> Vec<String> {
    if !matches!(name, "patch" | "write_file") {
        return Vec::new();
    }
    let path = args["path"].as_str().filter(|v| !v.trim().is_empty());
    let body = args["patch"].as_str().unwrap_or_default();
    if name == "write_file" || body.trim().is_empty() {
        return path.into_iter().map(str::to_owned).collect();
    }
    if path.is_some() || args["old_string"].as_str().is_some_and(|s| !s.is_empty()) {
        match args["mode"].as_str() {
            Some("replace") => return path.into_iter().map(str::to_owned).collect(),
            Some("patch") => {}
            _ => return Vec::new(),
        }
    }
    let mut paths = Vec::new();
    for line in body.lines() {
        let Some(header) = line.strip_prefix("***") else {
            continue;
        };
        let words = header.split_whitespace();
        if words.clone().eq(["Begin", "Patch"]) || words.eq(["End", "Patch"]) {
            continue;
        }
        let Some((op, rest)) = header.trim().split_once(':') else {
            continue;
        };
        let rest = rest.trim();
        match op.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["Update" | "Add" | "Delete", "File"] if !rest.is_empty() => paths.push(rest.into()),
            ["Move", "File"] => {
                let Some((from, to)) = rest.split_once("->") else {
                    return Vec::new();
                };
                if from.trim().is_empty() || to.trim().is_empty() {
                    return Vec::new();
                }
                paths.extend([from.trim().to_owned(), to.trim().to_owned()]);
            }
            ["Move", "to"] if !rest.is_empty() => paths.push(rest.into()),
            _ => return Vec::new(),
        }
    }
    paths
}
pub fn extract_landed_file_mutation_paths(name: &str, args: &Value, result: &str) -> Vec<String> {
    if !matches!(name, "write_file" | "patch") {
        return Vec::new();
    }
    if let Ok(data) = serde_json::from_str::<Value>(result) {
        let paths: Vec<_> = data["files_modified"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect();
        if !paths.is_empty() {
            return paths;
        }
        if let Some(p) = data["resolved_path"].as_str().filter(|v| !v.is_empty()) {
            return vec![p.into()];
        }
    }
    extract_file_mutation_targets(name, args)
}
/// Resolve existing ancestors even for a new file. An unresolved symlink or
/// permission error is a serialization barrier, never evidence of independence.
pub fn canonical_path(raw: &str, cwd: &Path) -> Option<PathBuf> {
    if raw.trim().is_empty() || raw.contains('\0') {
        return None;
    }
    let path = Path::new(raw);
    let joined = if let Ok(relative) = path.strip_prefix("~") {
        PathBuf::from(std::env::var_os(if cfg!(windows) {
            "USERPROFILE"
        } else {
            "HOME"
        })?)
        .join(relative)
    } else if raw.starts_with('~') {
        return None;
    } else {
        cwd.join(path)
    };
    if !joined.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => continue,
            Component::ParentDir => {
                out.pop();
                continue;
            }
            Component::Normal(s) => out.push(s),
            _ => {
                out.push(c);
                continue;
            }
        }
        match out.symlink_metadata() {
            Ok(_) => out = out.canonicalize().ok()?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    if cfg!(windows) {
        return Some(PathBuf::from(out.to_str()?.to_lowercase()));
    }
    Some(out)
}
pub fn paths_overlap(a: &Path, b: &Path) -> bool {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return false;
    }
    if a.starts_with(b) || b.starts_with(a) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(x), Ok(y)) = (a.metadata(), b.metadata()) {
            return x.dev() == y.dev() && x.ino() == y.ino();
        }
    }
    false
}
pub trait AdmissionPolicy {
    fn bridge(&self, _args: &Value) -> Option<(String, Value)> {
        None
    }
    fn context_engine(&self, _name: &str) -> bool {
        false
    }
    fn extended_deadline(&self, _name: &str) -> bool {
        false
    }
    fn mcp_parallel_safe(&self, _name: &str) -> bool {
        false
    }
}
impl AdmissionPolicy for () {}
#[derive(Default)]
pub struct BatchAdmission {
    pub name: String,
    pub paths: Vec<PathBuf>,
    pub is_writer: bool,
    pub barrier: Option<&'static str>,
}
pub(super) fn interactive(name: &str) -> bool {
    matches!(
        name,
        "clarify" | "manage_connections" | "manage_catalog" | "setup_beat" | "set_theme"
    )
}
pub fn classify_batch_admission(
    call: &Value,
    cwd: &Path,
    policy: &impl AdmissionPolicy,
) -> BatchAdmission {
    let f = &call["function"];
    let mut result = BatchAdmission {
        name: f["name"].as_str().unwrap_or_default().into(),
        ..Default::default()
    };
    if interactive(&result.name) {
        result.barrier = Some(SERIAL_INTERACTIVE_BARRIER);
        return result;
    }
    let parsed = f["arguments"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let mut args = parsed.unwrap_or_else(|| f["arguments"].clone());
    if !args.is_object() {
        result.barrier = Some(SERIAL_UNPARSEABLE_ARGS);
        return result;
    }
    if result.name == "tool_call" {
        if let Some((name, inner)) = policy.bridge(&args).filter(|(_, v)| v.is_object()) {
            result.name = name;
            args = inner;
        }
    }
    classify_resolved(&result.name, &args, cwd, policy)
}

pub(super) fn classify_resolved(
    name: &str,
    args: &Value,
    cwd: &Path,
    policy: &impl AdmissionPolicy,
) -> BatchAdmission {
    let mut result = BatchAdmission {
        name: name.into(),
        ..Default::default()
    };
    result.barrier = if policy.context_engine(name) {
        Some(SERIAL_NOT_PARALLEL_SAFE)
    } else if interactive(name) {
        Some(SERIAL_INTERACTIVE_BARRIER)
    } else if policy.extended_deadline(name) {
        Some(SERIAL_EXTENDED_DEADLINE)
    } else if matches!(name, "read_file" | "search_files" | "write_file" | "patch") {
        result.is_writer = matches!(name, "write_file" | "patch");
        let paths = if result.is_writer {
            extract_file_mutation_targets(name, args)
        } else if let Some(s) = args["path"].as_str().filter(|s| !s.trim().is_empty()) {
            if name == "search_files" {
                // Search tries the literal first, then comma/space separated
                // roots on a miss. Reserve every possible root before writes.
                let mut roots = vec![s.to_owned()];
                let parts: Vec<_> = if s.contains(',') {
                    s.split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .collect()
                } else {
                    s.split_whitespace().collect()
                };
                if parts.len() > 64 {
                    roots.clear()
                } else if parts.len() > 1 {
                    roots.extend(parts.into_iter().map(str::to_owned))
                }
                roots
            } else {
                vec![s.into()]
            }
        } else if name == "search_files" {
            vec![".".into()]
        } else {
            Vec::new()
        };
        for raw in paths {
            let Some(p) = canonical_path(&raw, cwd) else {
                result.paths.clear();
                break;
            };
            if !result.paths.contains(&p) {
                result.paths.push(p);
            }
        }
        result.paths.is_empty().then_some(SERIAL_UNKNOWN_SCOPE)
    } else if matches!(
        name,
        "connectors__execute"
            | "image_generate"
            | "session_search"
            | "skill_view"
            | "skills_list"
            | "vision_analyze"
            | "web_extract"
            | "web_search"
            | "tool_search"
            | "tool_describe"
    ) {
        None
    } else if name.starts_with("mcp__") {
        (!policy.mcp_parallel_safe(name)).then_some(SERIAL_SERVER_OPT_OUT)
    } else {
        Some(SERIAL_NOT_PARALLEL_SAFE)
    };
    result
}
#[derive(Debug, PartialEq, Eq)]
pub struct Segment {
    pub parallel: bool,
    pub indices: Vec<usize>,
}
#[derive(Default)]
pub struct BatchPlan {
    pub segments: Vec<Segment>,
    pub trace: BTreeMap<usize, Value>,
}
impl BatchPlan {
    fn sequential(&mut self, i: usize) {
        if let Some(s) = self.segments.last_mut().filter(|s| !s.parallel) {
            s.indices.push(i);
        } else {
            self.segments.push(Segment {
                parallel: false,
                indices: vec![i],
            });
        }
    }
    fn close(&mut self, run: &mut Vec<(usize, BatchAdmission)>) {
        if run.len() > 1 {
            self.segments.push(Segment {
                parallel: true,
                indices: run.iter().map(|v| v.0).collect(),
            });
        } else if let Some((i, _)) = run.first() {
            self.trace
                .entry(*i)
                .or_insert_with(|| json!({"index":i,"reason":SERIAL_SINGLETON_RUN}));
            self.sequential(*i);
        }
        run.clear();
    }
}
pub fn plan_tool_batch_segments(
    calls: &[Value],
    cwd: &Path,
    policy: &impl AdmissionPolicy,
) -> BatchPlan {
    plan_admissions(
        calls
            .iter()
            .map(|call| classify_batch_admission(call, cwd, policy)),
    )
}
pub(super) fn plan_admissions(admissions: impl IntoIterator<Item = BatchAdmission>) -> BatchPlan {
    let mut plan = BatchPlan::default();
    let mut run = Vec::new();
    for (i, admission) in admissions.into_iter().enumerate() {
        if let Some(reason) = admission.barrier {
            plan.trace.insert(i, json!({"index":i,"reason":reason}));
            plan.close(&mut run);
            plan.sequential(i);
            continue;
        }
        let conflict = admission.paths.iter().find_map(|path| {
            run.iter().find_map(|(idx, prev)| {
                ((admission.is_writer || prev.is_writer)
                    && prev.paths.iter().any(|p| paths_overlap(p, path)))
                .then_some(*idx)
            })
        });
        if let Some(idx) = conflict {
            plan.trace.insert(
                i,
                json!({"index":i,"reason":SERIAL_OVERLAPPING_WRITER,"waits_for":idx}),
            );
            plan.close(&mut run);
        }
        run.push((i, admission));
    }
    plan.close(&mut run);
    plan
}
pub fn should_parallelize_tool_batch(
    calls: &[Value],
    cwd: &Path,
    policy: &impl AdmissionPolicy,
) -> bool {
    matches!(
        plan_tool_batch_segments(calls, cwd, policy)
            .segments
            .as_slice(),
        [Segment { parallel: true, .. }]
    )
}

/// Project only the content needed for training, without cloning image bytes.
pub fn trajectory_content(content: &Value) -> Value {
    if let Some(parts) = content["content"]
        .as_array()
        .filter(|_| content["_multimodal"] == true)
    {
        if let Some(summary) = content["text_summary"].as_str().filter(|s| !s.is_empty()) {
            return json!(summary);
        }
        let text: Vec<_> = parts
            .iter()
            .filter(|p| p["type"] == "text")
            .filter_map(|p| p["text"].as_str())
            .collect();
        return if text.is_empty() {
            json!("[multimodal tool result]")
        } else {
            json!(text.join("\n"))
        };
    }
    if let Some(parts) = content.as_array() {
        return Value::Array(
            parts
                .iter()
                .map(|part| match part["type"].as_str() {
                    Some("image" | "input_image" | "image_url") => {
                        json!({"type":"text","text":"[screenshot]"})
                    }
                    _ => part.clone(),
                })
                .collect(),
        );
    }
    content.clone()
}

pub fn prefix_untrusted_tool_prefixes(value: &str) -> bool {
    ["browser_", "mcp_"]
        .iter()
        .any(|part| value.starts_with(part))
}

crate::native::patterns::compiled!(REDIRECT_OVERWRITE_PATTERN, r#"[^>]>[^>]|^>[^>]"#);

crate::native::patterns::compiled!(
    V4A_FILE_HEADER_PATTERN,
    r#"(?m)^\*\*\*\s*(?:Update|Add|Delete)\s+File:\s*(.+)$"#
);

crate::native::patterns::compiled!(
    V4A_MOVE_HEADER_PATTERN,
    r#"(?m)^\*\*\*\s*Move\s+File:\s*(.+?)\s*->\s*(.+)$"#
);

crate::native::patterns::compiled!(DELIMITER_TOKEN_PATTERN, r#"(?i)untrusted_tool_result"#);

crate::native::inputs::fields! {
    Args {
        path,
    }
    Msg {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        files_modified,
        resolved_path,
    }
    Item {
        text,
    }
}

pub const UNTRUSTED_WRAP_MIN_CHARS: usize = 32;
pub const ELISION_SCAN_MIN_CHARS: usize = 1_000;
pub const ELISION_SCAN_MAX_CHARS: usize = 65_536;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        content || [],
        text_summary,
    }
}

crate::native::inputs::required! {
    Args {
        patch,
    }
    BlockBody {
        error,
    }
    Entry {
        name,
    }
    Item {
        text,
    }
    Value {
        text_summary,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    BlockBody {
        message,
    }
    FunctionArgs {
        path,
    }
    UnderlyingArgs {
        calls || [],
    }
}

crate::native::inputs::assign! {
    Message {
        set_effect_disposition ["effect_disposition"],
        set_tool_output_risk ["_tool_output_risk"],
    }
    Value {
        set_content ["content"],
        set_text_summary ["text_summary"],
    }
}
