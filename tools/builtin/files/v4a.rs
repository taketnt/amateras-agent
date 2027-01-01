use super::{
    fuzzy::{fuzzy_find_and_replace, is_already_applied},
    guards::validate_relative,
    models::ending_of_line_at,
};
use serde_json::Value;
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum PatchShape {
    Replace,
    V4a,
}
pub fn patch_shape(v: &Value) -> Option<PatchShape> {
    let body = v["patch"].as_str().is_some_and(|s| !s.trim().is_empty());
    let fields = ["path", "old_string"]
        .iter()
        .any(|k| v[*k].as_str().is_some_and(|s| !s.is_empty()));
    match (body, fields, v["mode"].as_str()) {
        (true, false, _) | (true, true, Some("patch")) => Some(PatchShape::V4a),
        (false, true, _) | (true, true, Some("replace")) => Some(PatchShape::Replace),
        _ => None,
    }
}
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum OperationType {
    Add,
    Update,
    Delete,
    Move,
}
#[derive(Default)]
pub struct Hunk {
    pub hint: Option<String>,
    pub lines: Vec<(char, String)>,
}
pub struct PatchOperation {
    pub operation: OperationType,
    pub path: String,
    pub new_path: Option<String>,
    pub hunks: Vec<Hunk>,
}
fn marker(line: &str) -> Option<&str> {
    line.strip_prefix("***").map(str::trim)
}
pub fn parse_v4a_patch(body: &str) -> Result<Vec<PatchOperation>, &'static str> {
    if body.len() > 4 * 1024 * 1024 {
        return Err("oversized patch");
    }
    let mut ops: Vec<PatchOperation> = vec![];
    for line in body.lines() {
        if let Some(m) = marker(line) {
            if m.split_whitespace().eq(["Begin", "Patch"]) {
                ops.clear();
                continue;
            }
            if m.split_whitespace().eq(["End", "Patch"]) {
                break;
            }
            let (name, path) = m.split_once(':').ok_or("unsupported patch header")?;
            let op = match name.split_whitespace().collect::<Vec<_>>().as_slice() {
                ["Add", "File"] => OperationType::Add,
                ["Update", "File"] => OperationType::Update,
                ["Delete", "File"] => OperationType::Delete,
                ["Move", "File"] => OperationType::Move,
                _ => return Err("unknown operation"),
            };
            let (path, new_path) = if op == OperationType::Move {
                let (src, dst) = path.split_once("->").ok_or("missing move destination")?;
                validate_relative(dst.trim())?;
                (src, Some(dst.trim().to_owned()))
            } else {
                (path, None)
            };
            validate_relative(path.trim())?;
            if ops.len() >= 256 {
                return Err("too many operations");
            }
            ops.push(PatchOperation {
                path: path.trim().into(),
                operation: op,
                new_path,
                hunks: vec![],
            });
            continue;
        }
        let Some(op) = ops.last_mut() else { continue };
        if matches!(op.operation, OperationType::Delete | OperationType::Move)
            || line.is_empty()
            || line.starts_with('\\')
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("@@") {
            let hint = rest
                .split_once("@@")
                .map(|v| v.0.trim().to_owned())
                .filter(|s| !s.is_empty());
            op.hunks.push(Hunk {
                hint,
                lines: vec![],
            });
            continue;
        }
        if op.hunks.is_empty() {
            op.hunks.push(Hunk::default());
        }
        let item = if line.starts_with(['+', '-', ' ']) {
            (line.as_bytes()[0] as char, line[1..].into())
        } else {
            (' ', line.into())
        };
        op.hunks.last_mut().unwrap().lines.push(item);
    }
    if ops.is_empty() {
        return Err("empty patch");
    }
    for op in &mut ops {
        op.hunks.retain(|h| !h.lines.is_empty());
        if op.operation == OperationType::Update && op.hunks.is_empty() {
            return Err("update needs hunks");
        }
        if op.hunks.len() > 1024 {
            return Err("too many hunks");
        }
    }
    Ok(ops)
}
pub fn added_text(op: &PatchOperation) -> String {
    op.hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|v| v.0 == '+')
        .map(|v| v.1.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
fn insert(text: &mut String, hint: Option<&str>, rows: &[&str]) -> Result<(), &'static str> {
    if let Some(h) = hint {
        if let Some(i) = text.find(h) {
            if text[i + h.chars().next().ok_or("empty hint")?.len_utf8()..].contains(h) {
                return Err("ambiguous hint");
            }
            let eol = ending_of_line_at(text, i);
            let body = rows.join(eol);
            if let Some(pos) = text[i..].find('\n') {
                text.insert_str(i + pos + 1, &format!("{body}{eol}"));
            } else {
                text.push_str(eol);
                text.push_str(&body);
            }
            return Ok(());
        }
    }
    let eol = ending_of_line_at(text, text.len());
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(eol);
    }
    text.push_str(&rows.join(eol));
    text.push_str(eol);
    Ok(())
}
pub fn apply_update(op: &PatchOperation, source: &str) -> Result<String, &'static str> {
    let mut text = source.to_owned();
    for h in &op.hunks {
        let rows = |skip: char| {
            h.lines
                .iter()
                .filter(move |v| v.0 != skip)
                .map(|v| v.1.as_str())
                .collect::<Vec<_>>()
        };
        let old = rows('+');
        let new = rows('-');
        if old.is_empty() {
            insert(&mut text, h.hint.as_deref(), &new)?;
            continue;
        }
        if old == new {
            continue;
        }
        let old = old.join("\n");
        let new = new.join("\n");
        match fuzzy_find_and_replace(&text, &old, &new, false) {
            Ok(change) => text = change.content,
            Err("target not found") if is_already_applied(&text, &old, &new) => (),
            Err(e) => {
                let hint = h.hint.as_deref().ok_or(e)?;
                let i = text.find(hint).ok_or(e)?;
                if text[i + hint.len()..].contains(hint) {
                    return Err("ambiguous hint");
                }
                let lo = text[..i].char_indices().rev().nth(499).map_or(0, |p| p.0);
                let hi = i + text[i..]
                    .char_indices()
                    .nth(2000)
                    .map_or(text.len() - i, |p| p.0);
                let v = fuzzy_find_and_replace(&text[lo..hi], &old, &new, false)?;
                text.replace_range(lo..hi, &v.content);
            }
        }
    }
    Ok(text)
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct HunkLine {
        prefix: String,
        content: String,
    }
}

crate::native::records::snapshot! {
    pub struct ApplyResult {
        ok: bool,
        payload: String,
        lsp: Option<String> => null,
        lint: Option<serde_json::Map<String, serde_json::Value>> => null,
        write: Option<Vec<serde_json::Value>> => null,
        notes: Vec<String> => [],
    }
}

crate::native::records::labels! {
    PatchShape {
        Replace => "replace",
        V4a => "patch",
    }
}

crate::native::records::labels! {
    OperationType {
        Add => "add",
        Update => "update",
        Delete => "delete",
        Move => "move",
    }
}

crate::native::patterns::compiled!(BEGIN_MARKER_PATTERN, r#"^\*\*\*\s*Begin\s+Patch\s*$"#);

crate::native::patterns::compiled!(END_MARKER_PATTERN, r#"^\*\*\*\s*End\s+Patch\s*$"#);

crate::native::patterns::compiled!(HINT_PATTERN, r#"\A(?:@@\s*(.+?)\s*@@)"#);

crate::native::inputs::fields! {
    Args {
        mode,
        old_string,
        patch,
        path,
    }
}

crate::native::inputs::required! {
    Files {
        created,
        deleted,
        modified,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        pre_content ["pre_content"],
    }
}

crate::native::inputs::checks! {
    Args {
        has_old_string ["old_string"] truthy,
        has_path ["path"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_and_apply() {
        let ops = parse_v4a_patch(
            "*** Begin Patch\n*** Update File: a\n@@ head @@\n+added\n*** End Patch",
        )
        .unwrap();
        assert_eq!(
            apply_update(&ops[0], "head\r\nend").unwrap(),
            "head\r\nadded\r\nend"
        );
        assert!(parse_v4a_patch("*** Move File: a -> ../b").is_err());
    }
}
