//! Offline HTML session reader. Use already-redacted snapshots or explicitly approved raw data.
use super::session_export::{first, iso, plain};
use serde_json::Value;
use std::fmt::Write;

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn content_text(content: &Value) -> String {
    let Some(parts) = content.as_array() else {
        return plain(content);
    };
    parts
        .iter()
        .filter_map(|part| match part["type"].as_str() {
            Some("text") => Some(plain(&part["text"])),
            Some("image_url") => Some("[Image Attachment]".into()),
            _ if !part.is_object() => Some(plain(part)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn fold(out: &mut String, title: &str, body: &str) {
    let _ = write!(
        out,
        "<details><summary>{}</summary><pre>{}</pre></details>",
        escape_html(title),
        escape_html(body)
    );
}

fn messages_html(out: &mut String, session: &Value) {
    for row in session["messages"].as_array().into_iter().flatten() {
        let role = row["role"].as_str().unwrap_or("unknown");
        if role == "session_meta" {
            continue;
        }
        let class: String = role
            .to_ascii_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let _ = write!(
            out,
            "<article class=\"message-{class}\"><header>{} <time>{}</time></header>",
            escape_html(role),
            escape_html(&iso(&row["timestamp"], true))
        );
        for call in row["tool_calls"].as_array().into_iter().flatten() {
            let function = &call["function"];
            let name = first(function, &["name"], "unknown");
            fold(
                out,
                &format!("Tool Call: {name}"),
                &first(function, &["arguments"], "{}"),
            );
        }
        let body = content_text(&row["content"]);
        if !body.is_empty() {
            let _ = write!(out, "<pre>{}</pre>", escape_html(&body));
        }
        let reasoning = first(row, &["reasoning", "reasoning_content"], "");
        if !reasoning.is_empty() {
            fold(out, "Reasoning", &reasoning);
        }
        out.push_str("</article>");
    }
}

const DOCUMENT: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Amateras · Session history</title>
<style>
:root{color-scheme:light dark;--accent:#d47337;--line:#8885}
*{box-sizing:border-box}body{margin:0 auto;max-width:85rem;font:16px/1.55 system-ui;display:flex}
nav{position:sticky;top:0;width:19rem;height:100vh;overflow:auto;padding:1rem;border-right:1px solid var(--line)}
a{display:block;color:inherit;text-decoration:none;border-bottom:1px solid var(--line);padding:.8rem}
a:hover,summary:hover{color:var(--accent)}main{flex:1;min-width:0;padding:2rem}
section{max-width:55rem;margin:auto;padding-top:1rem}section:target{border-top:3px solid var(--accent)}
article,details{border:1px solid var(--line);border-radius:12px;margin:1rem 0;padding:1rem}
.message-user{border-left:4px solid var(--accent)}header{font-weight:650}
small,time{display:block;opacity:.72;font:normal .8rem/1.5 system-ui}
summary{cursor:pointer}pre{white-space:pre-wrap;font:inherit;margin-bottom:0}
body,pre{overflow-wrap:anywhere}details pre,.message-tool pre{font:14px/1.5 monospace}
@media(max-width:730px){body{display:block}nav{position:static;height:auto;max-height:35vh;width:100%}main{padding:1rem}}
@media print{nav{display:none}article{break-inside:avoid}}
</style></head><body>"#;

pub fn generate_multi_session_html_export(sessions: &[Value]) -> String {
    let mut out = DOCUMENT.to_owned();
    if sessions.len() > 1 {
        out.push_str("<nav><strong>Amateras History</strong>");
        for (index, session) in sessions.iter().enumerate() {
            let mut title = first(session, &["title", "preview"], "Untitled Session");
            if title.chars().count() > 50 {
                title = title.chars().take(47).collect::<String>() + "...";
            }
            let id = first(session, &["id", "session_id"], "N/A");
            let _ = write!(
                out,
                "<a href=\"#session-{index}\">{}<small>{} · {}</small></a>",
                escape_html(&title),
                escape_html(&id.chars().take(8).collect::<String>()),
                escape_html(&iso(&session["started_at"], true))
            );
        }
        out.push_str("</nav>");
    }
    out.push_str("<main>");
    for (index, session) in sessions.iter().enumerate() {
        let title = first(session, &["title", "preview"], "Untitled Session");
        let id = first(session, &["id", "session_id"], "N/A");
        let _ = write!(
            out,
            "<section id=\"session-{index}\"><h1>{}</h1><small>{} · {} · {} · {}</small>",
            escape_html(&title),
            escape_html(&id),
            escape_html(&plain(&session["source"])),
            escape_html(&plain(&session["model"])),
            escape_html(&iso(&session["started_at"], true))
        );
        if let Some(prompt) = session["system_prompt"].as_str().filter(|s| !s.is_empty()) {
            fold(&mut out, "System prompt", prompt);
        }
        messages_html(&mut out, session);
        out.push_str("</section>");
    }
    out.push_str("</main></body></html>");
    out
}

pub fn generate_html_export(session: &Value) -> String {
    generate_multi_session_html_export(std::slice::from_ref(session))
}

crate::native::inputs::fields! {
    Msg {
        content || "",
        reasoning,
        reasoning_content,
        role => "unknown",
        timestamp => 0,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text => "",
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Window {
        intersection_observer ["IntersectionObserver"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        reasoning_or_reasoning_content ["reasoning", "reasoning_content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tc {
        function => {},
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_image_url ["type"] eq => "image_url",
        type_is_text ["type"] eq => "text",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inert_markup_and_no_remote_images() {
        let html = generate_html_export(&json!({"title":"<script>","messages":[
            {"role":"session_meta","content":"internal-only"},
            {"role":"x\" onclick=\"bad","content":[{"type":"image_url","url":"https://example.org"}]}
        ]}));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("[Image Attachment]"));
        for bad in ["<script>", "internal-only", "onclick=\"bad", "https://"] {
            assert!(!html.contains(bad));
        }
    }

    #[test]
    fn sidebar_links_use_ordinals() {
        let html = generate_multi_session_html_export(&[json!({"id":"#x"}), json!({"id":"#x"})]);
        assert!(html.contains("href=\"#session-1\""));
        assert!(html.contains("id=\"session-0\""));
    }
}
