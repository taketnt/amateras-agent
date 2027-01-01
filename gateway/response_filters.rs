//! Live silence filtering and presentation. No model calls.
use super::session_display::TurnDisplay;
use crate::session_rules::display_kinds::*;
use serde_json::{json, Value};
pub const LIVE_GATEWAY_SILENT_MARKERS: [&str; 10] = [
    "[SILENT]", "SILENT", "NO_REPLY", "NO REPLY", "[静默]", "静默", "[沉默]", "沉默", "[审核]",
    "审核",
];
pub const NOTIFICATION_NO_REPLY_EXIT: &str = "notification_no_reply";
pub const PRODUCER_CARD_KINDS: [&str; 4] = [
    INTERNAL_NOTIFICATION_DISPLAY_KIND,
    PRODUCER_NOTICE_DISPLAY_KINDS[0],
    PRODUCER_NOTICE_DISPLAY_KINDS[1],
    "plugin_card",
];
pub fn storage_failure_reply(
    result: &Value,
    reason: &str,
    error: &str,
    translate: impl Fn(&str, Option<&str>) -> String,
) -> String {
    if result["tools_may_have_run"] == true {
        return translate(
            "session_persistence_failed",
            reason
                .split_once(':')
                .map(|(_, v)| v)
                .filter(|s| !s.is_empty()),
        );
    }
    translate(
        if reason.ends_with(":disk") || error.contains("disk") {
            "gateway.errors.session_storage_unavailable_disk"
        } else {
            "gateway.errors.session_storage_unavailable"
        },
        None,
    )
}
fn clean(s: &str) -> String {
    s.chars().filter(|c|!matches!(*c as u32,0xad|0x600..=0x605|0x61c|0x6dd|0x70f|0x890..=0x891|0x8e2|0x180e|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x2064|0x2066..=0x206f|0xfeff|0xfff9..=0xfffb|0x110bd|0x110cd|0x13430..=0x1343f|0x1bca0..=0x1bca3|0x1d173..=0x1d17a|0xe0001|0xe0020..=0xe007f)).collect()
}
fn canon(s: &str) -> String {
    clean(s)
        .to_uppercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("[ ", "[")
        .replace(" ]", "]")
}
fn trim_edges(s: &str) -> &str {
    s.trim_matches(|c: char| {
        "!\"#%&'()*,-./:;?@\\_{}«»‘’“”‥…、。〈〉《》「」『』【】！（），：；？".contains(c)
    })
    .trim()
}
fn matches_marker(s: &str, partial: bool) -> bool {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 64 {
        return false;
    }
    [s, trim_edges(s)].iter().any(|v| {
        let form = canon(v);
        !form.is_empty()
            && LIVE_GATEWAY_SILENT_MARKERS
                .iter()
                .any(|m| *m == form || (partial && m.starts_with(&form)))
    })
}
pub fn is_intentional_silence_response(s: &str) -> bool {
    matches_marker(s, false)
}
pub fn is_partial_silence_marker(s: &str) -> bool {
    matches_marker(s, true)
}
fn trailing(s: &str) -> Option<(&str, &str)> {
    let (a, b) = s.trim_end().rsplit_once('\n')?;
    (!a.trim().is_empty()).then_some((a.trim_end(), b))
}
pub fn strip_trailing_silence_marker(s: &str) -> &str {
    trailing(s)
        .filter(|(_, b)| is_intentional_silence_response(b))
        .map_or(s, |(a, _)| a)
}
pub fn ends_with_partial_silence_marker(s: &str) -> bool {
    trailing(s).is_some_and(|(_, b)| is_partial_silence_marker(b))
}
#[derive(Default)]
pub struct SilenceMarkerStreamHold {
    buf: String,
    sent: usize,
}
impl SilenceMarkerStreamHold {
    pub fn feed(&mut self, delta: &str) -> String {
        self.buf.push_str(delta);
        if is_partial_silence_marker(&self.buf) {
            return String::new();
        }
        let end = trailing(&self.buf)
            .filter(|(_, tail)| is_partial_silence_marker(tail))
            .map_or(self.buf.len(), |(head, _)| head.len());
        self.release(end)
    }
    pub fn finish(&mut self) -> String {
        if is_intentional_silence_response(&self.buf) {
            return String::new();
        }
        self.release(strip_trailing_silence_marker(&self.buf).len())
    }
    fn release(&mut self, end: usize) -> String {
        if end <= self.sent {
            return String::new();
        }
        let v = self.buf[self.sent..end].to_owned();
        self.sent = end;
        v
    }
}
fn unwrap_code(s: &str) -> &str {
    let mut s = s.trim();
    if let Some(inner) = s.strip_prefix("```").and_then(|v| v.strip_suffix("```")) {
        s = inner.split_once('\n').map_or(inner, |(_, x)| x).trim()
    }
    while s.len() >= 2 && s.starts_with('`') && s.ends_with('`') {
        s = s.trim_matches('`').trim()
    }
    s
}
fn damaged(s: &str) -> bool {
    let form = s
        .chars()
        .map(|c| {
            if ('！'..='～').contains(&c) {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect::<String>()
        .to_lowercase();
    let Some(body) = trim_edges(unwrap_code(&form)).strip_prefix('[') else {
        return false;
    };
    let letters = body.strip_suffix(']').unwrap_or(body).trim();
    if letters
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '[' | ']'))
    {
        return false;
    }
    if !body.ends_with(']') && "silent".starts_with(letters) {
        return true;
    }
    let a: Vec<char> = letters.chars().collect();
    let b: Vec<char> = "silent".chars().collect();
    if a.len() == b.len() {
        let d: Vec<usize> = (0..b.len()).filter(|&i| a[i] != b[i]).collect();
        return d.len() < 2
            || (d.len() == 2 && d[1] == d[0] + 1 && a[d[0]] == b[d[1]] && a[d[1]] == b[d[0]]);
    }
    let (long, short) = if a.len() > b.len() { (a, b) } else { (b, a) };
    long.len() == short.len() + 1
        && (0..long.len()).any(|i| long[..i] == short[..i] && long[i + 1..] == short[i..])
}
pub fn is_autonomous_silence_response(s: &str) -> bool {
    let clean = clean(s);
    let s = clean.trim();
    if s.is_empty() {
        return false;
    }
    let run = s.len() - s.trim_start_matches('`').len();
    let leading = if run > 0 {
        s[run..]
            .split_once(&s[..run])
            .map(|(v, _)| v)
            .filter(|v| !v.contains('\n'))
            .unwrap_or(s)
    } else {
        s
    };
    let c = canon(leading);
    LIVE_GATEWAY_SILENT_MARKERS
        .iter()
        .any(|m| m.starts_with('[') && c.starts_with(*m))
        || damaged(s)
        || [
            s,
            s.lines().next().unwrap_or(""),
            s.lines().next_back().unwrap_or(""),
        ]
        .iter()
        .any(|x| {
            is_intentional_silence_response(x) || is_intentional_silence_response(unwrap_code(x))
        })
}
pub(super) fn failed(v: &Value) -> bool {
    ["failed", "partial", "interrupted", "error"]
        .iter()
        .any(|&k| !v[k].is_null() && v[k] != false && v[k] != "" && v[k] != 0)
}
pub fn is_intentional_silence_agent_result(v: &Value, text: &str) -> bool {
    v.is_object()
        && v["failed"] != true
        && (is_intentional_silence_response(text)
            || (v["turn_exit_reason"] == NOTIFICATION_NO_REPLY_EXIT && text.trim().is_empty()))
}
pub fn is_machinery_display_kind(kind: &str) -> bool {
    MACHINERY_DISPLAY_KINDS.contains(&kind)
}
pub fn silence_allowed(kind: &str, expected: Option<bool>, allow: bool, result: &Value) -> bool {
    is_machinery_display_kind(kind)
        || expected == Some(false)
        || (allow && result.is_object() && !failed(result) && result["completed"] != false)
}
pub fn reply_expected_metadata(expected: Option<bool>) -> Value {
    expected.map_or_else(|| json!({}), |e| json!({"reply_expected":e}))
}
fn producer_card(event: &Value) -> bool {
    let m = &event["metadata"];
    event["internal"] == true
        && m["display_kind"]
            .as_str()
            .is_some_and(|s| PRODUCER_NOTICE_DISPLAY_KINDS.contains(&s))
        && m["display_text"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
}
pub fn display_kind_for_event(display: &TurnDisplay, event: &Value) -> Option<String> {
    if let Some(s) = display.admission_display(event)["kind"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        return Some(s.to_owned());
    }
    if producer_card(event) {
        return event["metadata"]["display_kind"]
            .as_str()
            .map(str::to_owned);
    }
    (event["internal"] == true
        || event["_heartbeat_session_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty()))
    .then(|| INTERNAL_NOTIFICATION_DISPLAY_KIND.to_owned())
}
pub fn display_metadata_for_event(display: &TurnDisplay, event: &Value) -> Value {
    let mut m = json!({});
    if producer_card(event) {
        m["display_text"] = event["metadata"]["display_text"].clone()
    }
    if display_kind_for_event(display, event).as_deref() == Some(INTERNAL_NOTIFICATION_DISPLAY_KIND)
    {
        let declared = &event["metadata"][PRESENTATION_KEY];
        let notice = event["turn_origin"].as_str().is_some_and(|s| !s.is_empty())
            || event["message_id"]
                .as_str()
                .and_then(identity_producer)
                .is_some_and(|s| NOTICE_PRODUCERS.contains(&s.as_str()));
        m[PRESENTATION_KEY] = json!(if declared == NOTICE_PRESENTATION
            || (declared.is_null() && notice)
        {
            NOTICE_PRESENTATION
        } else {
            USER_PRESENTATION
        })
    }
    let d = display.admission_display(event);
    for k in ["title_preview", "reply_to"] {
        if !d[k].is_null() && d[k] != "" {
            m[k] = d[k].clone()
        }
    }
    m
}
pub fn persisted_user_metadata_for_event(display: &TurnDisplay, event: &Value) -> Value {
    let mut v = display_metadata_for_event(display, event);
    if let Some(o) = display.admission_submission(event).as_object() {
        for (k, x) in o {
            v[k.as_str()] = x.clone()
        }
    }
    v
}

crate::native::patterns::compiled!(
    DAMAGED_MARKER_SHAPE_PATTERN,
    r#"\A(?:\[\s*([^\s\[\]]*)\s*(\]?))\z"#
);

crate::native::inputs::fields! {
    Metadata {
        display_kind,
        display_text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    AgentResult {
        completed,
        failed,
        turn_exit_reason,
    }
    Result {
        tools_may_have_run,
    }
}

pub const MARKER_LENGTH_CAP: usize = 64;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        reply_to,
        title_preview,
    }
}

crate::native::inputs::required! {
    Display {
        reply_to,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Error {
        disk ["disk"],
    }
}

crate::native::inputs::checks! {
    AgentResult {
        completed_is_not_false ["completed"] ne => false,
    }
    Result {
        tools_may_have_run_is_true ["tools_may_have_run"] eq => true,
    }
}
