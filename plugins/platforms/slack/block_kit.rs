//! Slack Block Kit rendering and limits. A None result asks the caller for plain text.
use serde_json::{json, Value};

pub const MAX_BLOCKS: usize = 50;
pub const MAX_SECTION_TEXT: usize = 3000;
pub const MAX_HEADER_TEXT: usize = 150;
pub const MAX_TABLE_ROWS: usize = 100;
pub const MAX_TABLE_COLS: usize = 20;
pub const MAX_TABLE_CHARS: usize = 10000;
pub type Block = Value;

fn text(s: &str) -> Value {
    json!({"type":"text","text":s})
}
fn nonempty(mut items: Vec<Value>) -> Vec<Value> {
    items.retain(|e| e["type"] != "text" || e["text"] != "");
    if items.is_empty() {
        items.push(text(" "));
    }
    items
}
fn rich(kind: &str, children: Vec<Value>) -> Value {
    json!({"type":"rich_text","elements":[{"type":kind,"elements":nonempty(children)}]})
}
fn pre(s: &str) -> Value {
    rich(
        "rich_text_preformatted",
        vec![text(s.trim_end_matches('\n'))],
    )
}

fn mention(body: &str) -> Option<Value> {
    let id = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    if let Some(user) = body.strip_prefix('@').filter(|s| id(s)) {
        Some(json!({"type":"user","user_id":user}))
    } else if let Some(channel) = body.strip_prefix('#').filter(|s| id(s)) {
        Some(json!({"type":"channel","channel_id":channel}))
    } else if let Some(group) = body.strip_prefix("!subteam^").filter(|s| id(s)) {
        Some(json!({"type":"usergroup","usergroup_id":group}))
    } else if matches!(body, "!here" | "!channel" | "!everyone") {
        Some(json!({"type":"broadcast","range":&body[1..]}))
    } else {
        None
    }
}
fn inline_token(s: &str) -> Option<(usize, Value)> {
    if let Some(after) = s.strip_prefix('`') {
        let (code, _) = after.split_once('`')?;
        if !code.is_empty() {
            return Some((
                code.len() + 2,
                json!({"type":"text","text":code,"style":{"code":true}}),
            ));
        }
    }
    if let Some(after) = s.strip_prefix('[') {
        let (label, href) = after.split_once("](")?;
        if label.is_empty() || label.contains(']') {
            return None;
        }
        let mut depth = 0;
        for (i, c) in href.char_indices() {
            match c {
                ')' if depth == 0 && i > 0 => {
                    return Some((
                        label.len() + i + 4,
                        json!({"type":"link","text":label,"url":&href[..i]}),
                    ))
                }
                '(' if depth == 0 && i > 0 => depth = 1,
                ')' if depth == 1 => depth = 0,
                '(' | ')' => break,
                _ if c.is_whitespace() && depth == 0 => break,
                _ => {}
            }
        }
    }
    if let Some(after) = s.strip_prefix('<') {
        let (inner, _) = after.split_once('>')?;
        let (body, label) = inner.split_once('|').unwrap_or((inner, inner));
        if let Some(el) = mention(body) {
            return Some((inner.len() + 2, el));
        }
        let (scheme, value) = body.split_once(':')?;
        if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && !value.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
        {
            return Some((
                inner.len() + 2,
                json!({"type":"link","url":body,"text":label}),
            ));
        }
    }
    None
}
fn emphasis(mut s: &str, style: &Value, out: &mut Vec<Value>, depth: u8) {
    while !s.is_empty() {
        let mut pair = None;
        if depth < 12 {
            for (marker, key) in [
                ("**", "bold"),
                ("__", "bold"),
                ("~~", "strike"),
                ("*", "italic"),
                ("_", "italic"),
            ] {
                for (i, _) in s.match_indices(marker) {
                    if key == "italic" && s[..i].ends_with(['*', '_']) {
                        continue;
                    }
                    let tail = &s[i + marker.len()..];
                    let Some(j) = tail.find(marker) else { break };
                    let mid = &tail[..j];
                    if mid.is_empty()
                        || mid.contains('\n')
                        || (key == "italic"
                            && (mid.trim() != mid
                                || tail[j + marker.len()..].starts_with(['*', '_'])))
                    {
                        continue;
                    }
                    pair = Some((i, marker, key, mid));
                    break;
                }
                if pair.is_some() {
                    break;
                }
            }
        }
        if let Some((i, marker, key, mid)) = pair {
            emphasis(&s[..i], style, out, depth + 1);
            let mut nested = style.clone();
            nested[key] = Value::Bool(true);
            emphasis(mid, &nested, out, depth + 1);
            s = &s[i + 2 * marker.len() + mid.len()..];
        } else {
            let mut el = text(s);
            if style.as_object().is_some_and(|m| !m.is_empty()) {
                el["style"] = style.clone();
            }
            out.push(el);
            break;
        }
    }
}

pub fn inline_elements(s: &str) -> Vec<Value> {
    let mut items = Vec::new();
    let mut start = 0;
    for (i, _) in s.match_indices(['`', '[', '<']) {
        if i < start || (s[i..].starts_with('[') && s[..i].ends_with('!')) {
            continue;
        }
        if let Some((len, el)) = inline_token(&s[i..]) {
            emphasis(&s[start..i], &json!({}), &mut items, 0);
            items.push(el);
            start = i + len;
        }
    }
    emphasis(&s[start..], &json!({}), &mut items, 0);
    nonempty(items)
}

fn row(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    for ch in line.trim().trim_matches('|').chars() {
        if ch == '|' && !cell.ends_with('\\') {
            cells.push(cell.trim().to_owned());
            cell.clear();
        } else {
            if ch == '|' {
                cell.pop();
            }
            cell.push(ch);
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

fn separator(line: &str) -> bool {
    let cells = row(line);
    cells.len() >= 2
        && cells.iter().all(|v| {
            let s = v.strip_prefix(':').unwrap_or(v);
            let s = s.strip_suffix(':').unwrap_or(s);
            !s.is_empty() && s.bytes().all(|b| b == b'-')
        })
}
fn table(rows: &[&str], sep: &str) -> Value {
    let cells: Vec<_> = rows.iter().map(|r| row(r)).collect();
    let cols = cells.iter().map(Vec::len).max().unwrap_or_default();
    let total: usize = cells.iter().flatten().map(|s| s.chars().count()).sum();
    if cols > MAX_TABLE_COLS || cells.len() > MAX_TABLE_ROWS || total > MAX_TABLE_CHARS {
        let mut widths = vec![0; cols];
        for r in &cells {
            for (i, s) in r.iter().enumerate() {
                widths[i] = widths[i].max(s.chars().count());
            }
        }
        // Avoid allocating a huge rectangular string for sparse untrusted tables.
        if widths
            .iter()
            .sum::<usize>()
            .saturating_add(cols.saturating_mul(3))
            .saturating_mul(rows.len())
            > 1_048_576
        {
            return pre(&rows.join("\n"));
        }
        let mut lines = Vec::new();
        for (i, r) in cells.iter().enumerate() {
            let line = widths
                .iter()
                .enumerate()
                .map(|(j, &w)| {
                    let value = r.get(j).map(String::as_str).unwrap_or("");
                    format!("{value:w$}")
                })
                .collect::<Vec<_>>()
                .join(" | ");
            lines.push(line.trim_end().to_owned());
            if i == 0 {
                lines.push(
                    widths
                        .iter()
                        .map(|w| "-".repeat(*w))
                        .collect::<Vec<_>>()
                        .join("-+-"),
                );
            }
        }
        return pre(&lines.join("\n"));
    }
    let mut settings: Vec<_> = row(sep)
        .iter()
        .take(cols)
        .map(|s| {
            let align = match (s.starts_with(':'), s.ends_with(':')) {
                (true, true) => "center",
                (_, true) => "right",
                _ => "left",
            };
            json!({"align":align})
        })
        .collect();
    while settings.last().is_some_and(|v| v["align"] == "left") {
        settings.pop();
    }
    let rendered: Vec<_> = cells
        .iter()
        .map(|r| {
            (0..cols)
                .map(|j| {
                    rich(
                        "rich_text_section",
                        inline_elements(r.get(j).map(String::as_str).unwrap_or("")),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut block = json!({"type":"table","rows":rendered});
    if !settings.is_empty() {
        block["column_settings"] = Value::Array(settings);
    }
    block
}

fn item(line: &str) -> Option<(usize, bool, String)> {
    let s = line.trim_start();
    let indent: usize = line[..line.len() - s.len()]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let tail = s.trim_start_matches(|c: char| c.is_ascii_digit());
    let ordered = tail.len() != s.len();
    let tail = if ordered {
        tail.strip_prefix(['.', ')'])?
    } else {
        tail.strip_prefix(['-', '+', '*'])?
    };
    tail.starts_with(char::is_whitespace)
        .then(|| ((indent / 2).min(5), ordered, tail.trim_start().into()))
}

fn list(lines: &[&str], i: &mut usize) -> Value {
    let mut items: Vec<(usize, bool, String)> = Vec::new();
    while let Some(line) = lines.get(*i) {
        if let Some(entry) = item(line) {
            items.push(entry);
        } else if line.trim().is_empty() {
            let mut j = *i + 1;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j == lines.len() || item(lines[j]).is_none() {
                break;
            }
            *i = j;
            continue;
        } else if line.starts_with([' ', '\t']) {
            if let Some(last) = items.last_mut() {
                last.2.push(' ');
                last.2.push_str(line.trim());
            }
        } else {
            break;
        }
        *i += 1;
    }
    let mut groups: Vec<Value> = Vec::new();
    let mut current = None;
    for (indent, ordered, s) in items {
        if current != Some((indent, ordered)) {
            current = Some((indent, ordered));
            let style = if ordered { "ordered" } else { "bullet" };
            groups
                .push(json!({"type":"rich_text_list","style":style,"indent":indent,"elements":[]}));
        }
        if let Some(children) = groups.last_mut().and_then(|v| v["elements"].as_array_mut()) {
            children.push(json!({"type":"rich_text_section","elements":inline_elements(&s)}));
        }
    }
    json!({"type":"rich_text","elements":groups})
}

pub fn split_text(mut s: &str, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    if s.chars().nth(limit).is_none() {
        return vec![s.to_owned()];
    }
    let fenced = s.contains("```");
    let max = if fenced {
        limit.saturating_sub(8).max(limit / 2).max(1)
    } else {
        limit
    };
    let mut chunks = Vec::new();
    let mut reopen = false;
    while !s.is_empty() {
        let cut = s.char_indices().nth(max).map_or(s.len(), |(i, _)| {
            s[..i].rfind('\n').filter(|j| *j > 0).unwrap_or(i)
        });
        let mut chunk = if reopen {
            format!("```\n{}", &s[..cut])
        } else {
            s[..cut].into()
        };
        reopen = fenced && chunk.matches("```").count() % 2 == 1;
        if reopen {
            chunk.push_str("\n```");
        }
        chunks.push(chunk);
        s = s[cut..].trim_start_matches('\n');
    }
    chunks
}

fn clamp(s: &str, limit: usize) -> String {
    if s.chars().nth(limit).is_none() {
        return s.to_owned();
    }
    s.chars()
        .take(limit - 1)
        .collect::<String>()
        .trim_end()
        .to_owned()
        + "…"
}
fn shallow(line: &str) -> Option<&str> {
    let s = line.trim_start();
    (line[..line.len() - s.len()].chars().count() <= 3).then_some(s)
}

fn quote(line: &str) -> Option<&str> {
    let body = shallow(line)?.strip_prefix('>')?;
    Some(body.strip_prefix(char::is_whitespace).unwrap_or(body))
}
fn divider(line: &str) -> bool {
    let Some(s) = shallow(line) else {
        return false;
    };
    let Some(c @ ('-' | '*' | '_')) = s.chars().next() else {
        return false;
    };
    s.chars().all(|v| v == c || v.is_whitespace()) && s.matches(c).count() >= 3
}
fn header(line: &str) -> Option<String> {
    let s = shallow(line)?;
    let tail = s.trim_start_matches('#');
    if !(1..=6).contains(&(s.len() - tail.len())) || !tail.starts_with(char::is_whitespace) {
        return None;
    }
    Some(
        tail.trim_end()
            .trim_end_matches('#')
            .replace(['*', '_', '~', '`'], "")
            .trim()
            .to_owned(),
    )
}

pub fn render_blocks(
    markdown: &str,
    formatter: Option<&dyn Fn(&str) -> String>,
) -> Option<Vec<Block>> {
    let normalized = markdown.replace("\r\n", "\n");
    let lines: Vec<_> = normalized.split('\n').collect();
    let mut blocks = Vec::new();
    let mut paragraph = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Value>| {
        let joined = para.join("\n");
        para.clear();
        let s = joined.trim();
        if s.is_empty() {
            return;
        }
        let formatted = formatter.map_or_else(|| s.to_owned(), |f| f(s));
        for chunk in split_text(&formatted, MAX_SECTION_TEXT) {
            out.push(json!({"type":"section","text":{"type":"mrkdwn","text":chunk}}));
        }
    };
    let mut i = 0;
    while i < lines.len() {
        if blocks.len() > MAX_BLOCKS {
            return None;
        }
        let line = lines[i];
        let s = line.trim_start();
        if s.is_empty() {
            flush(&mut paragraph, &mut blocks);
            i += 1;
            continue;
        }
        if s.starts_with("```") || s.starts_with("~~~") {
            flush(&mut paragraph, &mut blocks);
            let marker = &s[..s.len()
                - s.trim_start_matches(if s.starts_with('`') { '`' } else { '~' })
                    .len()];
            i += 1;
            let start = i;
            while i < lines.len() && !lines[i].trim_start().starts_with(marker) {
                i += 1;
            }
            blocks.push(pre(&lines[start..i].join("\n")));
            i += 1;
        } else if divider(line) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(json!({"type":"divider"}));
            i += 1;
        } else if let Some(title) = header(line) {
            flush(&mut paragraph, &mut blocks);
            if !title.is_empty() {
                blocks.push(
                    json!({"type":"header","text":{"type":"plain_text","emoji":true,
                    "text":clamp(&title,MAX_HEADER_TEXT)}}),
                );
            }
            i += 1;
        } else if line.contains('|') && i + 1 < lines.len() && separator(lines[i + 1]) {
            flush(&mut paragraph, &mut blocks);
            let sep = lines[i + 1];
            let mut rows = vec![line];
            i += 2;
            while i < lines.len() && lines[i].contains('|') {
                rows.push(lines[i]);
                i += 1;
            }
            blocks.push(table(&rows, sep));
        } else if quote(line).is_some() {
            flush(&mut paragraph, &mut blocks);
            let mut children = Vec::new();
            while let Some(body) = lines.get(i).and_then(|l| quote(l)) {
                if !children.is_empty() {
                    children.push(text("\n"));
                }
                children.extend(inline_elements(body));
                i += 1;
            }
            blocks.push(rich("rich_text_quote", children));
        } else if item(line).is_some() {
            flush(&mut paragraph, &mut blocks);
            blocks.push(list(&lines, &mut i));
        } else {
            paragraph.push(line);
            i += 1;
        }
    }
    flush(&mut paragraph, &mut blocks);
    (!blocks.is_empty() && blocks.len() <= MAX_BLOCKS).then_some(blocks)
}

fn clamp_obj(obj: &mut Value, limit: usize) {
    if let Some(s) = obj["text"].as_str() {
        let shortened = clamp(s, limit);
        obj["text"] = Value::String(shortened);
    }
}

pub fn sanitize_blocks(blocks: &[Block]) -> Option<Vec<Block>> {
    let mut out = Vec::new();
    for input in blocks {
        let Some(kind) = input["type"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut block = input.clone();
        match kind {
            "section" | "header" => {
                let body = kind == "section"
                    && (input["fields"].as_array().is_some_and(|v| !v.is_empty())
                        || input["accessory"]
                            .as_object()
                            .is_some_and(|v| !v.is_empty()));
                if !body
                    && input["text"]["text"]
                        .as_str()
                        .unwrap_or_default()
                        .trim()
                        .is_empty()
                {
                    continue;
                }
                if input["text"].is_object() {
                    clamp_obj(
                        &mut block["text"],
                        if kind == "header" {
                            MAX_HEADER_TEXT
                        } else {
                            MAX_SECTION_TEXT
                        },
                    );
                }
            }
            "context" | "actions" | "rich_text" | "context_actions" => {
                let Some(children) = block["elements"].as_array_mut().filter(|v| !v.is_empty())
                else {
                    continue;
                };
                if kind == "context" {
                    for child in children {
                        if child["type"] == "mrkdwn" || child["type"] == "plain_text" {
                            clamp_obj(child, MAX_SECTION_TEXT);
                        }
                    }
                }
            }
            "table" => {
                if input["rows"].as_array().is_none_or(|v| v.is_empty()) {
                    continue;
                }
                if let Some(settings) = input["column_settings"]
                    .as_array()
                    .filter(|v| v.iter().any(|s| !s.is_object()))
                {
                    let mut fixed: Vec<Value> = settings
                        .iter()
                        .map(|s| if s.is_object() { s.clone() } else { json!({}) })
                        .collect();
                    while fixed
                        .last()
                        .is_some_and(|v| v.as_object().is_some_and(|o| o.is_empty()))
                    {
                        fixed.pop();
                    }
                    if fixed.is_empty() {
                        if let Some(obj) = block.as_object_mut() {
                            obj.remove("column_settings");
                        }
                    } else {
                        block["column_settings"] = Value::Array(fixed);
                    }
                }
            }
            _ => {}
        }
        out.push(block);
        if out.len() == MAX_BLOCKS {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

crate::native::patterns::compiled!(HEADER_PATTERN, r#"^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$"#);

crate::native::patterns::compiled!(FENCE_PATTERN, r#"\A(?:^\s*(`{3,}|~{3,})(.*)$)"#);

crate::native::patterns::compiled!(ORDERED_PATTERN, r#"^(\s*)(\d+)[.)]\s+(.*)$"#);

crate::native::patterns::compiled!(BULLET_PATTERN, r#"^(\s*)[-*+]\s+(.*)$"#);

crate::native::patterns::compiled!(QUOTE_PATTERN, r#"^\s{0,3}>\s?(.*)$"#);

crate::native::patterns::compiled!(
    TABLE_SEP_PATTERN,
    r#"\A(?:^\s*\|?\s*:?-{1,}:?\s*(\|\s*:?-{1,}:?\s*)+\|?\s*$)"#
);

crate::native::patterns::compiled!(INLINE_CODE_PATTERN, r#"`([^`]+)`"#);

crate::native::patterns::compiled!(
    SLACK_LINK_PATTERN,
    r#"<([a-zA-Z][a-zA-Z0-9+.\-]*:[^>|]+)(?:\|([^>]+))?>"#
);

crate::native::patterns::compiled!(
    SLACK_MENTION_PATTERN,
    r#"<(@[A-Z0-9]+|#[A-Z0-9]+|!subteam\^[A-Z0-9]+|!(?:here|channel|everyone))(?:\|[^>]*)?>"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        accessory,
        column_settings,
        fields,
        rows,
        text,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Block {
        type_field ["type"],
    }
    Cur {
        elements,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    El {
        type_field ["type"],
    }
    TextObj {
        text || "",
    }
}

crate::native::inputs::edits! {
    Block {
        pop_column_settings remove ["column_settings"] => null,
    }
}

crate::native::inputs::assign! {
    Block {
        set_column_settings ["column_settings"],
        set_elements ["elements"],
        set_text ["text"],
    }
    Clamped {
        set_text ["text"],
    }
    El {
        set_style ["style"],
    }
    LinkEl {
        set_style ["style"],
    }
}

crate::native::inputs::checks! {
    Block {
        has_accessory ["accessory"] truthy,
        has_elements ["elements"] truthy,
        has_fields ["fields"] truthy,
        has_rows ["rows"] truthy,
    }
}

crate::native::inputs::normalized! {
    TextObj {
        text_strip ["text"] trim false true => "",
    }
}
