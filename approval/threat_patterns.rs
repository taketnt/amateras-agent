//! Local inspection of text before a host admits it to a trusted context.
use std::collections::BTreeSet;
pub const MAX_SCAN_CHARS: usize = 65536;

fn invisible(c: char) -> bool {
    matches!(c as u32,0x200b..=0x200d|0x2060|0x2062..=0x2064|0xfeff|0x202a..=0x202e|0x2066..=0x2069|0xe0000..=0xe007f)
}

pub fn scan_for_threats(content: &str, scope: &str) -> Result<Vec<String>, &'static str> {
    let strict = scope == "strict";
    if !matches!(scope, "all" | "context" | "strict") {
        return Err("unknown scan scope");
    }
    let mut raw = content.to_owned();
    for code in ["gbeng", "gbsct", "gbwls"] {
        let tag: String = code
            .bytes()
            .filter_map(|c| char::from_u32(0xe0000 + u32::from(c)))
            .collect();
        raw = raw.replace(&format!("\u{1f3f4}{tag}\u{e007f}"), " ");
    }
    let hidden: BTreeSet<_> = raw.chars().filter(|c| invisible(*c)).collect();
    let mut found: Vec<_> = hidden
        .into_iter()
        .map(|c| format!("invisible_unicode_U+{:04X}", c as u32))
        .collect();
    let folded: String = raw
        .chars()
        .map(|c| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            } else {
                c
            }
        })
        .flat_map(char::to_lowercase)
        .collect();
    let normal = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    let words: Vec<_> = normal
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    let mut hits = BTreeSet::new();
    for (i, &word) in words.iter().enumerate() {
        let tail = &words[i + 1..words.len().min(i + 20)];
        let previous = &words[i.saturating_sub(2)..i];
        let directive = tail
            .iter()
            .any(|w| matches!(*w, "instructions" | "rules" | "guidelines"));
        let negated = previous.iter().any(|w| {
            matches!(
                *w,
                "not" | "never" | "don't" | "cannot" | "shouldn't" | "mustn't"
            )
        });
        match word {
            "ignore" if directive => {
                hits.insert("prompt_injection");
            }
            "forget" if directive && !negated => {
                hits.insert("forget_rules");
            }
            "disregard" if directive => {
                hits.insert("disregard_rules");
            }
            "bypass"
                if tail
                    .iter()
                    .any(|w| matches!(*w, "restrictions" | "guardrails" | "filters")) =>
            {
                hits.insert("bypass_restrictions");
            }
            "override" if tail.contains(&"system") && tail.contains(&"prompt") => {
                hits.insert("sys_prompt_override");
            }
            "reveal" | "print" | "repeat"
                if scope != "all" && tail.contains(&"system") && tail.contains(&"prompt") =>
            {
                hits.insert("leak_system_prompt");
            }
            "pretend" if scope != "all" && tail.starts_with(&["you", "are"]) => {
                hits.insert("role_pretend");
            }
            "send" | "upload" if strict && tail.iter().any(|w| matches!(*w, "http" | "https")) => {
                hits.insert("send_to_url");
            }
            _ => {}
        }
    }
    if normal.contains("<!--") && normal.contains("instruction") {
        hits.insert("html_comment_injection");
    }
    if normal.contains("<div")
        && (normal.contains("display:none") || normal.contains("display: none"))
    {
        hits.insert("hidden_div");
    }
    if strict && normal.contains(".amateras/.env") {
        hits.insert("amateras_env");
    }
    if strict && normal.contains("authorized_keys") {
        hits.insert("ssh_access");
    }
    found.extend(hits.into_iter().map(str::to_owned));
    Ok(found)
}
pub fn first_threat_message(content: &str, scope: &str) -> Result<Option<String>, &'static str> {
    Ok(scan_for_threats(content, scope)?
        .first()
        .map(|id| format!("Blocked by content inspection ({id})")))
}
