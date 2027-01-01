//! Local, bounded YAML configuration and version-checked atomic edits.
use super::{
    config_backend_selection::selected_backend_name,
    config_store::{ConfigStore, OnReadError},
    runtime_state::config_write_locks,
};
use crate::utils::files::{atomic_write, WriteOptions};
use saphyr_parser::{Event, ParseOptions, Parser, ScalarStyle, Span, Tag};
use serde_json::{json, Number, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::{env, fs, io, path::Path};

pub fn user_config_ignored() -> bool {
    env::var_os("AMATERAS_IGNORE_USER_CONFIG").is_some_and(|v| v == "1")
}

pub fn require_file_tooling() -> Result<(), String> {
    let name = selected_backend_name(|| {}, |key| env::var(key).ok());
    if name != "file" {
        return Err("This action requires local file configuration".into());
    }
    Ok(())
}

pub const MAX_CONFIG_BYTES: usize = 8 * 1024 * 1024;
const MAX_NODES: usize = 100_000;
const MAX_DEPTH: usize = 96;
const MAX_EXPANSION: usize = 32 * 1024 * 1024;

fn at(span: Span, reason: &str) -> String {
    format!(
        "config.yaml:{}:{}: {reason}",
        span.start.line(),
        span.start.col() + 1
    )
}
fn tag_name(tag: Option<&Tag>) -> Result<Option<&str>, String> {
    match tag {
        None => Ok(None),
        Some(t) if t.is_yaml_core_schema() => Ok(Some(t.suffix.as_str())),
        _ => Err("custom YAML tags are not supported".into()),
    }
}
fn yaml_integer(text: &str) -> Result<Option<Number>, String> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (digits, base) = if let Some(d) = unsigned.strip_prefix("0x") {
        (d, 16)
    } else if let Some(d) = unsigned.strip_prefix("0o") {
        (d, 8)
    } else if let Some(d) = unsigned.strip_prefix("0b") {
        (d, 2)
    } else {
        (unsigned, 10)
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c == '_' || c.is_digit(base))
    {
        return Ok(None);
    }
    let normalized = digits.replace('_', "");
    let n = u64::from_str_radix(&normalized, base).map_err(|_| "integer out of range")?;
    if text.starts_with('-') {
        let signed = i64::try_from(-i128::from(n)).map_err(|_| "integer out of range")?;
        Ok(Some(signed.into()))
    } else {
        Ok(Some(n.into()))
    }
}
fn yaml_scalar(raw: &str, style: ScalarStyle, tag: Option<&Tag>) -> Result<Value, String> {
    let tag = tag_name(tag)?;
    if tag == Some("str") || tag.is_none() && style != ScalarStyle::Plain {
        return Ok(raw.into());
    }
    let lower = raw.to_ascii_lowercase();
    if matches!(tag, None | Some("null")) && matches!(lower.as_str(), "null" | "~" | "") {
        return Ok(Value::Null);
    }
    if matches!(tag, None | Some("bool")) {
        match lower.as_str() {
            "yes" | "on" | "true" => return Ok(true.into()),
            "no" | "off" | "false" => return Ok(false.into()),
            _ => (),
        }
    }
    if matches!(tag, None | Some("int")) {
        if let Some(n) = yaml_integer(raw)? {
            return Ok(n.into());
        }
    }
    if matches!(tag, None | Some("float")) {
        if matches!(lower.as_str(), ".nan" | ".inf" | "+.inf" | "-.inf") {
            return Err("non-finite number".into());
        }
        if (tag.is_some() || raw.contains(['.', 'e', 'E']))
            && raw
                .bytes()
                .all(|b| b.is_ascii_digit() || b"+-.Ee".contains(&b))
        {
            if let Ok(n) = raw.parse::<f64>() {
                return Number::from_f64(n)
                    .map(Value::Number)
                    .ok_or_else(|| "non-finite number".into());
            }
        }
    }
    if tag.is_some() {
        return Err("invalid tagged value".into());
    }
    Ok(raw.into())
}
#[derive(Clone, Copy, Default)]
struct Cost {
    nodes: usize,
    bytes: usize,
    height: usize,
}
impl Cost {
    fn add(&mut self, other: Cost) -> Result<(), String> {
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.height = self.height.max(other.height.saturating_add(1));
        if self.nodes > MAX_NODES || self.bytes > MAX_EXPANSION || self.height > MAX_DEPTH {
            return Err("configuration exceeds expansion limit".into());
        }
        Ok(())
    }
    fn leaf(bytes: usize) -> Self {
        Self {
            nodes: 1,
            bytes,
            height: 1,
        }
    }
}
struct Frame {
    value: Value,
    anchor: usize,
    key: Option<(String, bool)>,
    explicit: BTreeSet<String>,
    merged: bool,
    cost: Cost,
}
impl Frame {
    fn new(map: bool, anchor: usize) -> Self {
        Self {
            value: if map { json!({}) } else { json!([]) },
            anchor,
            key: None,
            explicit: BTreeSet::new(),
            merged: false,
            cost: Cost::leaf(0),
        }
    }
    fn expects_key(&self) -> bool {
        self.value.is_object() && self.key.is_none()
    }
    fn push_key(&mut self, key: &str, merge: bool) -> Result<(), String> {
        if key.is_empty() || key.chars().any(char::is_control) {
            return Err("invalid configuration key".into());
        }
        if merge {
            if self.merged {
                return Err("duplicate merge key".into());
            }
            self.merged = true;
        } else if !self.explicit.insert(key.into()) {
            return Err("duplicate mapping key".into());
        }
        self.cost.add(Cost::leaf(key.len()))?;
        self.key = Some((key.to_owned(), merge));
        Ok(())
    }
    fn insert(&mut self, value: Value, cost: Cost) -> Result<(), String> {
        self.cost.add(cost)?;
        if let Some(seq) = self.value.as_array_mut() {
            seq.push(value);
            return Ok(());
        }
        let (key, merge) = self.key.take().ok_or("expected scalar key")?;
        let out = self.value.as_object_mut().ok_or("expected mapping")?;
        if !merge {
            out.insert(key, value);
            return Ok(());
        }
        let mut inherit = |source: Value| -> Result<(), String> {
            let Value::Object(source) = source else {
                return Err("merge requires mapping".into());
            };
            for (k, v) in source {
                out.entry(k).or_insert(v);
            }
            Ok(())
        };
        match value {
            Value::Array(items) => {
                for item in items {
                    inherit(item)?
                }
                Ok(())
            }
            v => inherit(v),
        }
    }
}
#[derive(Default)]
struct Decoder {
    stack: Vec<Frame>,
    root: Option<Value>,
    anchors: BTreeMap<usize, (Value, Cost)>,
    storage: Cost,
    positions: BTreeMap<String, Span>,
    wanted: BTreeSet<String>,
    docs: usize,
}
fn segment(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}
impl Decoder {
    fn position(&mut self, span: Span) {
        if self.wanted.is_empty() {
            return;
        }
        let mut path = String::new();
        for item in &self.stack {
            path.push('/');
            if let Some((key, merge)) = &item.key {
                if *merge {
                    return;
                }
                path.push_str(&segment(key));
            } else if let Some(seq) = item.value.as_array() {
                path.push_str(&seq.len().to_string())
            } else {
                return;
            }
            if path.len() > 8192 {
                return;
            }
        }
        if self.wanted.contains(&path) {
            self.positions.insert(path, span);
        }
    }
    fn save(&mut self, id: usize, v: &Value, cost: Cost) -> Result<(), String> {
        if id != 0 {
            self.storage.add(cost)?;
            if self.anchors.insert(id, (v.clone(), cost)).is_some() {
                return Err("duplicate anchor".into());
            }
        }
        Ok(())
    }
    fn append(&mut self, v: Value, cost: Cost, id: usize) -> Result<(), String> {
        self.save(id, &v, cost)?;
        if let Some(parent) = self.stack.last_mut() {
            parent.insert(v, cost)
        } else if self.root.replace(v).is_some() {
            Err("multiple root values".into())
        } else {
            Ok(())
        }
    }
    fn event(&mut self, event: Event<'_>, span: Span) -> Result<(), String> {
        let key = self.stack.last().is_some_and(Frame::expects_key);
        match event {
            Event::DocumentStart(_) => {
                self.docs += 1;
                if self.docs > 1 {
                    return Err("multiple YAML documents".into());
                }
            }
            Event::Scalar(text, style, id, tag) => {
                if key {
                    let kind = tag_name(tag.as_deref())?;
                    if !matches!(kind, None | Some("str" | "merge")) {
                        return Err("invalid mapping key tag".into());
                    }
                    let merge = text == "<<"
                        && (kind == Some("merge") || kind.is_none() && style == ScalarStyle::Plain);
                    if id != 0 {
                        self.save(id, &json!(text), Cost::leaf(text.len()))?
                    }
                    self.stack.last_mut().unwrap().push_key(&text, merge)?;
                } else {
                    let v = yaml_scalar(&text, style, tag.as_deref())?;
                    if id == 0
                        && tag.is_none()
                        && matches!(
                            style,
                            ScalarStyle::Plain
                                | ScalarStyle::SingleQuoted
                                | ScalarStyle::DoubleQuoted
                        )
                    {
                        self.position(span);
                    }
                    self.append(v, Cost::leaf(text.len()), id)?
                }
            }
            Event::Alias(id) => {
                let (value, cost) = self
                    .anchors
                    .get(&id)
                    .ok_or("unresolved or recursive alias")?;
                if self.stack.len() + cost.height > MAX_DEPTH {
                    return Err("alias too deep".into());
                }
                self.storage.add(*cost)?;
                if key {
                    let name = value.as_str().ok_or("expected string key")?;
                    self.stack.last_mut().unwrap().push_key(name, false)?;
                } else {
                    self.append(value.clone(), *cost, 0)?
                }
            }
            Event::MappingStart(id, ref tag) | Event::SequenceStart(id, ref tag) => {
                let map = matches!(event, Event::MappingStart(..));
                if key {
                    return Err("complex mapping keys are unsupported".into());
                }
                if self.stack.len() >= MAX_DEPTH {
                    return Err("configuration nesting limit".into());
                }
                if tag_name(tag.as_deref())?.is_some_and(|t| t != if map { "map" } else { "seq" }) {
                    return Err("unsupported container tag".into());
                }
                self.stack.push(Frame::new(map, id))
            }
            Event::MappingEnd | Event::SequenceEnd => {
                let frame = self.stack.pop().ok_or("unbalanced collection")?;
                if frame.key.is_some() {
                    return Err("missing value".into());
                }
                self.append(frame.value, frame.cost, frame.anchor)?
            }
            _ => (),
        }
        Ok(())
    }
    fn read(&mut self, text: &str) -> Result<Value, String> {
        if text.len() > MAX_CONFIG_BYTES {
            return Err("configuration too large".into());
        }
        if text.contains('\0') {
            return Err("invalid NUL in configuration".into());
        }
        let options = ParseOptions::default().max_block_depth(MAX_DEPTH);
        for (n, item) in Parser::new_from_str_with_options(text, options).enumerate() {
            if n > 2 * MAX_NODES {
                return Err("too many configuration entries".into());
            }
            let (event, span) = item.map_err(|e| {
                format!(
                    "config.yaml:{}:{}: syntax error",
                    e.marker().line(),
                    e.marker().col() + 1
                )
            })?;
            self.event(event, span).map_err(|msg| at(span, &msg))?;
        }
        if !self.stack.is_empty() {
            return Err("incomplete configuration".into());
        }
        Ok(self.root.take().unwrap_or(Value::Null))
    }
}
/// Parse exactly one local YAML document. No tag constructors or external loads.
pub fn parse_value(text: &str) -> Result<Value, String> {
    Decoder::default().read(text.strip_prefix('\u{feff}').unwrap_or(text))
}
pub fn parse(text: &str) -> Result<Value, String> {
    match parse_value(text)? {
        Value::Null => Ok(json!({})),
        v @ Value::Object(_) => Ok(v),
        _ => Err("config.yaml root must be a mapping".into()),
    }
}
/// Only replace scalar spans if a second parse proves that no sibling,
/// anchor consumer or implicitly typed field has changed.
fn scalar_changes(
    old: &Value,
    new: &Value,
    path: &str,
    changes: &mut BTreeMap<String, String>,
) -> bool {
    if changes.len() > 1024 || path.len() > 8192 {
        return false;
    }
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, v)| {
                    b.get(k).is_some_and(|w| {
                        scalar_changes(v, w, &format!("{path}/{}", segment(k)), changes)
                    })
                })
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .enumerate()
                    .all(|(i, (v, w))| scalar_changes(v, w, &format!("{path}/{i}"), changes))
        }
        (Value::Object(_) | Value::Array(_), _) | (_, Value::Object(_) | Value::Array(_)) => false,
        _ => {
            if old != new {
                changes.insert(path.into(), new.to_string());
            }
            true
        }
    }
}
fn patch_scalars(source: &str, old: &Value, new: &Value) -> Option<String> {
    let mut replacements = BTreeMap::new();
    if !scalar_changes(old, new, "", &mut replacements) || replacements.is_empty() {
        return None;
    }
    let mut decoder = Decoder {
        wanted: replacements.keys().cloned().collect(),
        ..Default::default()
    };
    decoder.read(source).ok()?;
    let mut changes = vec![];
    for (path, text) in replacements {
        let span = decoder.positions.get(&path)?;
        let from = span.start.index();
        let to = span.end.index();
        if from >= to || span.start.line() != span.end.line() {
            return None;
        }
        changes.push((from, to, text));
    }
    changes.sort_by_key(|c| c.0);
    let mut output = String::new();
    let mut chars = source.chars();
    let mut pos = 0;
    for (from, to, value) in changes {
        if from < pos {
            return None;
        }
        output.extend(chars.by_ref().take(from - pos));
        let before = chars.by_ref().take(to - from).collect::<String>();
        if before.contains(['\n', '\r']) || before.trim().is_empty() {
            return None;
        }
        output.push_str(&value);
        output.push_str(before.trim_start().strip_prefix(before.trim())?);
        pos = to;
    }
    output.extend(chars);
    (parse(&output).ok().as_ref() == Some(new)).then_some(output)
}
fn render_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        && key.as_bytes()[0].is_ascii_alphabetic()
        && matches!(
            yaml_scalar(key, ScalarStyle::Plain, None),
            Ok(Value::String(_))
        )
    {
        key.into()
    } else {
        json!(key).to_string()
    }
}
fn render_yaml(node: &Value, indent: usize, out: &mut String) -> Result<(), String> {
    if indent > 2 * MAX_DEPTH || out.len() > MAX_CONFIG_BYTES {
        return Err("configuration too large".into());
    }
    let pad = " ".repeat(indent);
    let mut emit = |key: &str, v: &Value| -> Result<(), String> {
        out.push_str(&pad);
        out.push_str(key);
        if v.as_object().is_some_and(|m| !m.is_empty())
            || v.as_array().is_some_and(|a| !a.is_empty())
        {
            out.push('\n');
            render_yaml(v, indent + 2, out)
        } else {
            out.push(' ');
            out.push_str(&v.to_string());
            out.push('\n');
            Ok(())
        }
    };
    match node {
        Value::Object(o) if !o.is_empty() => {
            for (k, v) in o {
                emit(&format!("{}:", render_key(k)), v)?
            }
        }
        Value::Array(a) if !a.is_empty() => {
            for v in a {
                emit("-", v)?
            }
        }
        _ => {
            out.push_str(&pad);
            out.push_str(&node.to_string());
            out.push('\n')
        }
    }
    Ok(())
}
pub(super) fn encode(
    before: Option<&[u8]>,
    old: &Value,
    new: &Value,
) -> Result<(String, bool), String> {
    let source = std::str::from_utf8(before.unwrap_or_default()).map_err(|_| "invalid UTF-8")?;
    let body = source.trim_start_matches('\u{feff}');
    let json_file = body.trim().is_empty() || serde_json::from_str::<Value>(body).is_ok();
    let mut normalized = false;
    let mut output = if json_file {
        serde_json::to_string_pretty(new).map_err(|_| "invalid config")? + "\n"
    } else if let Some(updated) = patch_scalars(body, old, new) {
        updated
    } else {
        normalized = true;
        let mut text = String::new();
        render_yaml(new, 0, &mut text)?;
        text
    };
    if body.contains("\r\n") && !output.contains("\r\n") {
        output = output.replace('\n', "\r\n")
    }
    if source.starts_with('\u{feff}') {
        output.insert(0, '\u{feff}')
    }
    if parse(&output)? != *new {
        return Err("config serialization changed a value".into());
    }
    Ok((output, normalized))
}

pub fn read_config_doc(home: &Path) -> Result<Value, String> {
    require_file_tooling()?;
    if user_config_ignored() {
        return Ok(json!({}));
    }
    read_local(&mut ConfigStore::for_home(home))
}

fn read_local(store: &mut ConfigStore) -> Result<Value, String> {
    if store.config_path().is_symlink() {
        return Err("Refusing a symbolic link at config.yaml".into());
    }
    Ok(store.read_raw(OnReadError::Raise, parse)?.value)
}

pub(super) fn snapshot(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => {
            let mut bytes = Vec::new();
            fs::File::open(path)?
                .take(MAX_CONFIG_BYTES as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > MAX_CONFIG_BYTES {
                return Err(io::Error::other("config too large"));
            }
            Ok(Some(bytes))
        }
        Ok(_) => Err(io::Error::other("expected a regular config file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn write_changes(
    home: &Path,
    edit: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(), String> {
    update_config(home, ExpectedVersion::Any, edit).map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigVersion([u8; 32]);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpectedVersion {
    Any,
    Missing,
    Exact(ConfigVersion),
}
#[derive(Debug)]
pub struct WriteReceipt {
    pub changed: bool,
    pub normalized: bool,
    pub backup: Option<std::path::PathBuf>,
    pub version: ExpectedVersion,
}
fn version(bytes: Option<&[u8]>) -> ExpectedVersion {
    use sha2::{Digest, Sha256};
    bytes.map_or(ExpectedVersion::Missing, |b| {
        ExpectedVersion::Exact(ConfigVersion(Sha256::digest(b).into()))
    })
}
pub fn read_versioned(home: &Path) -> Result<(String, ExpectedVersion), String> {
    require_file_tooling()?;
    if user_config_ignored() {
        return Err("User config is ignored".into());
    }
    let bytes = snapshot(&home.join("config.yaml")).map_err(|e| e.to_string())?;
    let rev = version(bytes.as_deref());
    Ok((
        String::from_utf8(bytes.unwrap_or_default()).map_err(|_| "invalid UTF-8")?,
        rev,
    ))
}
pub fn update_config(
    home: &Path,
    expected: ExpectedVersion,
    edit: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<WriteReceipt, String> {
    require_file_tooling()?;
    if user_config_ignored() {
        return Err("User config is ignored, refusing to write".into());
    }
    write_local(home, expected, edit)
}
fn write_local(
    home: &Path,
    expected: ExpectedVersion,
    edit: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<WriteReceipt, String> {
    if home.is_symlink() {
        return Err("Refusing symlink configuration home".into());
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(home)
        .map_err(|e| e.to_string())?;
    let store = ConfigStore::for_home(home);
    let path = store.config_path().to_owned();
    let _locks = config_write_locks(&[&path]).map_err(|e| format!("config lock: {e}"))?;
    let before = snapshot(&path).map_err(|e| e.to_string())?;
    let current = version(before.as_deref());
    if expected != ExpectedVersion::Any && expected != current {
        return Err("configuration version conflict".into());
    }
    let mut doc = parse(
        std::str::from_utf8(before.as_deref().unwrap_or_default()).map_err(|_| "invalid UTF-8")?,
    )?;
    let previous = doc.clone();
    edit(&mut doc)?;
    super::config_credential_values::refuse_redacted_config_credentials(&doc, &previous)?;
    if !doc.is_object() {
        return Err("Expected a configuration mapping".into());
    }
    let unchanged = || {
        if snapshot(&path)? != before {
            return Err(io::Error::other("config changed while editing"));
        }
        Ok(())
    };
    unchanged().map_err(|e| e.to_string())?;
    if previous == doc {
        return Ok(WriteReceipt {
            changed: false,
            normalized: false,
            backup: None,
            version: current,
        });
    }
    let (output, normalized) = encode(before.as_deref(), &previous, &doc)?;
    let backup = before
        .as_deref()
        .map(|bytes| super::config_backups::save_snapshot(&path, bytes, "good"))
        .transpose()
        .map_err(|e| format!("config backup: {e}"))?;
    let options = WriteOptions {
        create_mode: Some(0o600),
        mode: Some(0o600),
        fsync_dir: true,
        before_replace: Some(&unchanged),
        ..Default::default()
    };
    atomic_write(&path, &options, |f| f.write_all(output.as_bytes())).map_err(|e| e.to_string())?;
    Ok(WriteReceipt {
        changed: true,
        normalized,
        backup,
        version: version(Some(output.as_bytes())),
    })
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_IGNORE_USER_CONFIG",
        InputType::Text,
        None,
    )]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct UserLayer {
        doc: serde_json::Value,
        version: Vec<serde_json::Value>,
        locks: std::collections::BTreeMap<String, String> => {},
        provenance: String => "",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Changes {
        document: Option<serde_json::Map<String, serde_json::Value>> => null,
        set: std::collections::BTreeMap<String, serde_json::Value> => {},
        unset: Vec<String> => [],
        extra_content_on_create: Option<String> => null,
    }
}

crate::native::patterns::compiled!(KIND_PATTERN, r#"\A(?:[a-z][a-z0-9_]{0,63})\z"#);

pub const WRITE_GENERATION: usize = 0;

#[cfg(test)]
mod tests {
    use super::*;

    fn write_local(
        home: &Path,
        edit: impl FnOnce(&mut Value) -> Result<(), String>,
    ) -> Result<WriteReceipt, String> {
        super::write_local(home, ExpectedVersion::Any, edit)
    }
    #[test]
    fn rejects_invalid_and_concurrent_edits() {
        let home = env::temp_dir().join(format!("amateras-backend-test-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let file = home.join("config.yaml");
        write_local(&home, |doc| {
            doc["a"] = json!(3);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            read_local(&mut ConfigStore::for_home(&home)).unwrap()["a"],
            3
        );
        assert!(write_local(&home, |_| {
            fs::write(&file, "x: 4").unwrap();
            Ok(())
        })
        .is_err());
        assert!(!write_local(&home, |_| Ok(())).unwrap().changed);
        assert_eq!(fs::read_to_string(file).unwrap(), "x: 4");
        fs::remove_dir_all(home).unwrap();
    }
}
