use crate::agent::message_metadata::{data_use_requirement, stamp_data_use};
use serde_json::{json, Value};
pub const DEFAULT_KEEP_LAST: usize = 2;
pub const MAX_KEEP_LAST: usize = 100;

// Python int accepts decimal digits from other scripts, including full-width
// input. Each decimal block contains the ten consecutive values 0 through 9.
fn decimal(c: char) -> Option<usize> {
    if c.is_ascii() {
        return c.to_digit(10).map(|v| v as usize);
    }
    const ZEROES: &[u32] = &[
        0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6,
        0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
        0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60,
        0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0,
        0x1e950, 0x1fbf0,
    ];
    let n = u32::from(c);
    let i = ZEROES.partition_point(|&z| z <= n);
    let digit = n - ZEROES[i.checked_sub(1)?];
    (digit < 10).then_some(digit as usize)
}

fn coerce_keep(token: &str) -> usize {
    let digits = token.strip_prefix(['+', '-']).unwrap_or(token);
    let mut count = 0;
    let mut after_digit = false;
    let mut length = 0;
    for c in digits.chars() {
        if c == '_' && after_digit {
            after_digit = false;
            continue;
        }
        let Some(digit) = decimal(c) else {
            return DEFAULT_KEEP_LAST;
        };
        length += 1;
        if length > 4300 {
            return DEFAULT_KEEP_LAST;
        }
        count = (count * 10 + digit).min(MAX_KEEP_LAST);
        after_digit = true;
    }
    if !after_digit {
        DEFAULT_KEEP_LAST
    } else if token.starts_with('-') {
        1
    } else {
        count.max(1)
    }
}

pub fn parse_partial_compress_args(raw: &str) -> (bool, usize, Option<String>) {
    let text = raw.trim();
    let text = if text.to_ascii_lowercase().starts_with("up to here") {
        &text[6..]
    } else {
        text
    };
    let mut tokens = text.split_whitespace();
    let head = tokens.next().unwrap_or("").to_ascii_lowercase();
    let count = tokens.next();
    if head == "here" || (matches!(head.as_str(), "--keep" | "-k") && count.is_some()) {
        return (true, count.map_or(DEFAULT_KEEP_LAST, coerce_keep), None);
    }
    if let Some(keep) = head.strip_prefix("--keep=") {
        return (true, coerce_keep(keep), None);
    }
    (
        false,
        DEFAULT_KEEP_LAST,
        (!text.is_empty()).then(|| text.into()),
    )
}

pub fn extract_compress_flags(raw: &str) -> (String, bool, bool) {
    let (mut preview, mut aggressive) = (false, false);
    let mut kept = vec![];
    for part in raw.split_whitespace() {
        match part.to_ascii_lowercase().as_str() {
            "--preview" | "--dry-run" | "--dryrun" => preview = true,
            "--aggressive" => aggressive = true,
            _ => kept.push(part),
        }
    }
    (kept.join(" "), preview, aggressive)
}

pub fn split_history_for_partial_compress(
    history: &[Value],
    keep_last: usize,
) -> (&[Value], &[Value]) {
    let start = history
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, m)| m["role"] == "user")
        .take(keep_last.max(1))
        .map(|(idx, _)| idx)
        .last()
        .unwrap_or(0);
    history.split_at(if start == 0 { history.len() } else { start })
}

pub fn rejoin_compressed_head_and_tail(mut head: Vec<Value>, tail: &[Value]) -> Vec<Value> {
    let mut rest = tail;
    if let (Some(last), Some(first)) = (head.last_mut(), tail.first()) {
        let role = &last["role"];
        if *role == first["role"] && (*role == "assistant" || *role == "user") {
            if let (Some(a), Some(b)) = (last["content"].as_str(), first["content"].as_str()) {
                let requirements: Vec<_> =
                    data_use_requirement([&*last, first]).into_iter().collect();
                last["content"] = format!("{a}\n\n{b}").into();
                stamp_data_use(last, &requirements);
                rest = &tail[1..];
            } else {
                let opposite = if *role == "assistant" {
                    "user"
                } else {
                    "assistant"
                };
                head.push(json!({"role":opposite,"content":""}));
            }
        }
    }
    head.extend_from_slice(rest);
    head
}

pub fn summarize_compress_preview(
    history: &[Value],
    partial: bool,
    keep_last: usize,
    focus: Option<&str>,
    tokens: usize,
) -> Value {
    let (head, tail) = if partial {
        split_history_for_partial_compress(history, keep_last)
    } else {
        history.split_at(history.len())
    };
    let digits = tokens.to_string();
    let mut groups = digits
        .as_bytes()
        .rchunks(3)
        .map(|chunk| std::str::from_utf8(chunk).unwrap())
        .collect::<Vec<_>>();
    groups.reverse();
    let mut lines = vec![
        "Preview — no changes made.".to_string(),
        format!(
            "Would compress {} of {} message(s) (~{} tokens currently in context).",
            head.len(),
            history.len(),
            groups.join(",")
        ),
    ];
    if !tail.is_empty() {
        lines.push(format!(
            "Boundary: keeping the last {keep_last} exchange(s) ({} message(s)) verbatim.",
            tail.len()
        ));
    } else if partial {
        lines.push(
            "Boundary: 'here' split would keep everything — falling back to full compression."
                .into(),
        );
    }
    if let Some(topic) = focus.filter(|s| !s.is_empty()) {
        lines.push(format!("Focus topic: \"{topic}\""));
    }
    lines.push("Run the command again without --preview to apply.".into());
    json!({"head_count":head.len(),"tail_count":tail.len(),"total":history.len(),"partial":!tail.is_empty(),"lines":lines})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimal_counts_are_not_limited_to_ascii() {
        for (arg, n) in [
            ("here ３", 3),
            ("--keep=１_０", 10),
            ("-k +٧", 7),
            ("here -९", 1),
            ("here 1__2", 2),
            ("here 1_", 2),
            ("here Ⅳ", 2),
        ] {
            assert_eq!(parse_partial_compress_args(arg), (true, n, None));
        }
        assert_eq!(coerce_keep(&"9".repeat(4301)), DEFAULT_KEEP_LAST);
    }

    #[test]
    fn flags_and_bounded_history() {
        assert_eq!(
            extract_compress_flags("Up --DryRun To Here --aggressive"),
            ("Up To Here".into(), true, true)
        );
        for (s, n) in [
            ("UP TO HERE 3", 3),
            ("-k -1", 1),
            ("--keep=101", 100),
            ("here bad", 2),
        ] {
            assert_eq!(parse_partial_compress_args(s), (true, n, None));
        }
        let rows = [
            json!({"role":"user"}),
            json!({"role":"tool"}),
            json!({"role":"user"}),
        ];
        assert_eq!(split_history_for_partial_compress(&rows, 2).0.len(), 3);
        let preview = summarize_compress_preview(&rows, true, 1, None, 12345);
        assert_eq!(preview["tail_count"], 1);
        assert!(preview["lines"][1].as_str().unwrap().contains("12,345"));
    }
    #[test]
    fn rejoin_keeps_restrictions_and_separates_multimodal_content() {
        let a = json!({"role":"user","content":"a","data_use":["z"]});
        let b = json!({"role":"user","content":"b","data_use":["a","z"]});
        let merged = rejoin_compressed_head_and_tail(vec![a.clone()], &[b]);
        assert_eq!(merged[0]["display_metadata"]["data_use"], json!(["a", "z"]));
        assert_eq!(merged[0]["content"], "a\n\nb");
        let split =
            rejoin_compressed_head_and_tail(vec![a], &[json!({"role":"user","content":[]})]);
        assert_eq!(split[1]["role"], "assistant");
        assert_eq!(split.len(), 3);
    }
}
