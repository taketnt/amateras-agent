//! Local cache-miss attribution. No request bodies, response text or endpoints are persisted.
use super::divergence::{diverged_at, request_pieces, Pieces};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub const CARRY_FIELD: &str = "prompt_cache_miss_v1";
pub const CARRY_PIECES: usize = 4096;
pub const MISS_READ_SHARE: f64 = 0.5;
const KINDS: [(&str, char); 7] = [
    ("model", 'm'),
    ("tools", 't'),
    ("system", 's'),
    ("user", 'u'),
    ("assistant", 'a'),
    ("tool", 'T'),
    ("other", 'o'),
];
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
fn encode(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let bits = u32::from_be_bytes([
            0,
            c[0],
            c.get(1).copied().unwrap_or_default(),
            c.get(2).copied().unwrap_or_default(),
        ]);
        for i in 0..4 {
            out.push(if i > c.len() {
                '='
            } else {
                B64[((bits >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}
fn decode(s: &str) -> Option<Vec<u8>> {
    if s.len() > CARRY_PIECES * 24 || s.len() % 4 != 0 {
        return None;
    }
    let mut bytes = Vec::new();
    for group in s.as_bytes().chunks_exact(4) {
        let mut acc = 0u32;
        for &b in group {
            acc = (acc << 6)
                | if b == b'=' {
                    0
                } else {
                    B64.iter().position(|v| *v == b)? as u32
                };
        }
        bytes.push((acc >> 16) as u8);
        if group[2] != b'=' {
            bytes.push((acc >> 8) as u8);
        }
        if group[3] != b'=' {
            bytes.push(acc as u8);
        }
    }
    (encode(&bytes) == s).then_some(bytes)
}
fn marker(v: &Value) -> Option<&str> {
    match v {
        Value::Object(m) => v["cache_control"]["ttl"]
            .as_str()
            .or_else(|| m.values().find_map(marker)),
        Value::Array(a) => a.iter().find_map(marker),
        _ => None,
    }
}
fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))[..16].into()
}
pub fn sent_body(api: &Value) -> Value {
    let mut m = api.as_object().cloned().unwrap_or_default();
    if let Some(extra) = api["extra_body"].as_object() {
        m.extend(extra.clone());
    }
    Value::Object(m)
}
pub fn request_cache_key(api: &Value) -> String {
    let v = sent_body(api);
    let parts = json!([
        v["prompt_cache_key"],
        marker(&v),
        v["prompt_cache_options"]["ttl"],
        v["prompt_cache_retention"]
    ]);
    if parts
        .as_array()
        .is_some_and(|a| a.iter().all(|v| v.is_null() || v == ""))
    {
        String::new()
    } else {
        digest(&parts)
    }
}
fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
}
pub fn request_effort(v: &Value) -> Option<String> {
    let e = &v["extra_body"];
    [
        &v["reasoning_effort"],
        &e["reasoning_effort"],
        &v["reasoning"]["effort"],
        &e["reasoning"]["effort"],
        &v["output_config"]["effort"],
    ]
    .into_iter()
    .find_map(text)
}
pub fn request_thinking(v: &Value) -> Option<String> {
    let e = &v["extra_body"];
    let t = if e["thinking"].is_object() {
        &e["thinking"]
    } else {
        &v["thinking"]
    };
    if t.is_object() {
        let kind = text(&t["type"]).unwrap_or_else(|| "set".into());
        return Some(if let Some(n) = t["budget_tokens"].as_i64() {
            format!("{kind}:{n}")
        } else {
            kind
        });
    }
    e["reasoning"]["enabled"].as_bool().map(|b| {
        if b {
            "enabled".into()
        } else {
            "disabled".into()
        }
    })
}
pub struct RequestContext<'a> {
    pub session_id: &'a str,
    pub child: bool,
    pub sent_at: f64,
    pub clock_reason: Option<&'a str>,
    pub expired: bool,
    pub rewrites: u64,
    pub route: &'a str,
}
#[derive(Clone, Default)]
pub struct Usage {
    pub read: u64,
    pub write: Option<u64>,
    pub prompt: u64,
    pub reported: bool,
    pub prompt_reported: bool,
}
fn tagged(m: &Value, k: &str) -> bool {
    m[k].as_str().is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_:.-".contains(&b))
    })
}
fn nat(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| n < (1u64 << 53))
}
fn when(v: &Value) -> bool {
    v.as_f64().is_some_and(|t| (0.0..1e11).contains(&t))
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
}
fn scoped(v: &Value) -> bool {
    matches!(v["scope"].as_str(), Some("main" | "child"))
}
fn valid_report(v: &Value) -> bool {
    v.is_null()
        || (exact(
            v,
            &[
                "at",
                "kind",
                "cause",
                "confidence",
                "read_tokens",
                "write_tokens",
                "prompt_tokens",
                "diverged_at",
            ],
        ) && when(&v["at"])
            && matches!(v["kind"].as_str(), Some("expected" | "surprise"))
            && matches!(
                v["confidence"].as_str(),
                Some("expected" | "likely" | "possible" | "unknown")
            )
            && tagged(v, "cause")
            && tagged(v, "diverged_at")
            && nat(&v["read_tokens"])
            && nat(&v["prompt_tokens"])
            && (v["write_tokens"].is_null() || nat(&v["write_tokens"])))
}
fn visible(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() <= max && s.bytes().all(|b| (32..=126).contains(&b)))
}
fn parse_facts(v: &Value) -> Option<Pieces> {
    if !exact(
        v,
        &[
            "kinds",
            "digests",
            "effort",
            "thinking",
            "sent_at",
            "clock_reason",
            "clock_expired",
            "session_id",
            "rewrites",
            "scope",
            "cache_key",
            "upstream",
            "route",
        ],
    ) || !scoped(v)
        || !when(&v["sent_at"])
        || !nat(&v["rewrites"])
        || !v["clock_expired"].is_boolean()
        || !visible(&v["session_id"], 256)
        || (!v["upstream"].is_null() && !visible(&v["upstream"], 128))
        || ["effort", "thinking", "clock_reason"]
            .iter()
            .any(|k| !v[*k].is_null() && !tagged(v, k))
        || ["route", "cache_key"].iter().any(|k| {
            !v[*k].as_str().is_some_and(|s| {
                s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        })
    {
        return None;
    }
    let kinds = v["kinds"].as_str()?;
    if kinds.len() > CARRY_PIECES || !kinds.is_ascii() {
        return None;
    }
    let bytes = decode(v["digests"].as_str()?)?;
    if bytes.len() != kinds.len() * 16 {
        return None;
    }
    kinds
        .chars()
        .zip(bytes.chunks_exact(16))
        .map(|(c, b)| {
            Some((
                KINDS.iter().find(|(_, code)| *code == c)?.0,
                b.try_into().ok()?,
            ))
        })
        .collect()
}
fn cause(prev: &Value, cur: &Value, point: &str) -> (&'static str, &'static str) {
    if prev["clock_reason"] != cur["clock_reason"] {
        match cur["clock_reason"].as_str() {
            Some("compacted") => return ("expected", "compaction"),
            Some("route_changed") => return ("expected", "route_change"),
            Some("session_rotated") => return ("expected", "new_session"),
            _ => (),
        }
    }
    if prev["session_id"] != cur["session_id"] {
        return ("expected", "new_session");
    }
    if prev["rewrites"] != cur["rewrites"] {
        return ("expected", "compaction");
    }
    if point == "model"
        || (prev["route"] != "" && cur["route"] != "" && prev["route"] != cur["route"])
    {
        return ("expected", "route_change");
    }
    let c = if !prev["upstream"].is_null()
        && !cur["upstream"].is_null()
        && prev["upstream"] != cur["upstream"]
    {
        "upstream_changed"
    } else if prev["scope"] != cur["scope"] || prev["cache_key"] != cur["cache_key"] {
        "scope_changed"
    } else if point == "tools" {
        "tools_changed"
    } else if point == "system" {
        "system_changed"
    } else if matches!(point, "user" | "assistant" | "tool" | "other" | "truncated") {
        "history_changed"
    } else if prev["thinking"] != cur["thinking"] {
        "thinking_changed"
    } else if prev["effort"] != cur["effort"] {
        "effort_changed"
    } else if cur["clock_expired"] == true {
        "expired"
    } else {
        "unexplained"
    };
    ("surprise", c)
}
fn add(v: &mut Value, k: &str, n: u64) {
    v[k] = json!(v[k].as_u64().unwrap_or_default().saturating_add(n));
}
pub struct MissLedger {
    state: Value,
    answered: Pieces,
    pending: Option<(u64, Value, Pieces)>,
    sequence: u64,
}
impl Default for MissLedger {
    fn default() -> Self {
        Self {
            state: json!({"scope":"main","observed":null,"requests":0,"expected":0,"surprises":0,"recached_tokens":0,
            "written_tokens":0,"writes_unknown":0,"answered_cached":0,"rewrites_pending":0,"answered":null,"last":null,"children":null}),
            answered: vec![],
            pending: None,
            sequence: 0,
        }
    }
}
impl MissLedger {
    pub fn observe_request(&mut self, api: &Value, ctx: RequestContext<'_>) -> Option<u64> {
        self.pending = None;
        let pieces = request_pieces(&sent_body(api));
        let carry = if pieces.len() <= CARRY_PIECES {
            pieces.as_slice()
        } else {
            &[]
        };
        let kinds: String = carry
            .iter()
            .map(|(kind, _)| {
                KINDS
                    .iter()
                    .find(|(k, _)| k == kind)
                    .map_or('o', |(_, c)| *c)
            })
            .collect();
        let bytes: Vec<_> = carry.iter().flat_map(|(_, b)| b.iter().copied()).collect();
        let current = json!({"kinds":kinds,"digests":encode(&bytes),"session_id":ctx.session_id,
            "effort":request_effort(api),"thinking":request_thinking(api),"sent_at":ctx.sent_at,"clock_reason":ctx.clock_reason,
            "clock_expired":ctx.expired,"rewrites":ctx.rewrites,"scope":if ctx.child{"child"}else{"main"},
            "cache_key":request_cache_key(api),"upstream":null,"route":if ctx.route.is_empty(){String::new()}else{digest(&json!(ctx.route))}});
        parse_facts(&current)?;
        self.sequence = self.sequence.checked_add(1)?;
        self.pending = Some((self.sequence, current, pieces));
        Some(self.sequence)
    }
    pub fn abandon_request(&mut self, id: u64) {
        if self.pending.as_ref().is_some_and(|p| p.0 == id) {
            self.pending = None;
        }
    }
    pub fn observe_response(
        &mut self,
        id: u64,
        usage: Usage,
        upstream: Option<&str>,
    ) -> Option<Value> {
        if self.pending.as_ref()?.0 != id {
            return None;
        }
        let (_, mut current, pieces) = self.pending.take()?;
        current["upstream"] = json!(upstream
            .filter(|s| !s.is_empty())
            .map(|s| digest(&json!(s))));
        let v = &mut self.state;
        add(v, "requests", 1);
        v["scope"] = current["scope"].clone();
        if !usage.reported {
            v["observed"] = json!("unreported");
            return None;
        }
        let rewritten = v["rewrites_pending"].as_u64().unwrap_or_default() > 0;
        v["rewrites_pending"] = json!(0);
        let mut cached = v["answered_cached"].as_u64().unwrap_or_default();
        if usage.prompt_reported && usage.prompt > 0 {
            cached = cached.min(usage.prompt);
        }
        let next = usage
            .write
            .map_or(usage.read.max(cached), |w| usage.read.saturating_add(w));
        v["answered_cached"] = json!(if next == 0 { cached } else { next });
        let point = diverged_at(Some(&self.answered), &pieces);
        let (mut kind, mut reason) = cause(&v["answered"], &current, point);
        let first = v["answered"].is_null() || cached == 0;
        v["answered"] = current;
        self.answered = pieces;
        if first {
            v["observed"] = json!("first");
            return None;
        }
        if usage.read >= cached.div_ceil(2) {
            v["observed"] = json!("hit");
            return None;
        }
        v["observed"] = json!("miss");
        if rewritten && kind == "surprise" {
            kind = "expected";
            reason = "compaction";
        }
        let confidence = if kind == "expected" {
            add(v, "expected", 1);
            "expected"
        } else {
            add(v, "surprises", 1);
            add(
                v,
                "recached_tokens",
                usage.prompt.saturating_sub(usage.read),
            );
            add(v, "written_tokens", usage.write.unwrap_or_default());
            add(v, "writes_unknown", u64::from(usage.write.is_none()));
            match reason {
                "expired" => "possible",
                "unexplained" => "unknown",
                _ => "likely",
            }
        };
        let report = json!({"at":v["answered"]["sent_at"],"kind":kind,"cause":reason,"confidence":confidence,
            "read_tokens":usage.read,"write_tokens":usage.write,"prompt_tokens":usage.prompt,"diverged_at":point});
        v["last"] = report.clone();
        Some(report)
    }
    pub fn note_compaction(&mut self) {
        add(&mut self.state, "rewrites_pending", 1);
    }
    pub fn fold_child(&mut self, report: &Value) -> bool {
        if report.is_null() || !valid_report(report) {
            return false;
        }
        let tally = &mut self.state["children"];
        if tally.is_null() {
            *tally = json!({"expected":0,"surprises":0,"written_tokens":0,"last":null});
        }
        if report["kind"] == "expected" {
            add(tally, "expected", 1);
        } else {
            add(tally, "surprises", 1);
            add(
                tally,
                "written_tokens",
                report["write_tokens"].as_u64().unwrap_or_default(),
            );
        }
        tally["last"] = report.clone();
        true
    }
    pub fn payload(&self) -> Option<Value> {
        if self.state["observed"].is_null() {
            return None;
        }
        let mut v = self.state.clone();
        for k in ["answered", "answered_cached", "rewrites_pending"] {
            v.as_object_mut()?.remove(k);
        }
        Some(v)
    }
    pub fn export_state(&self) -> Option<Value> {
        if self.state["requests"] == 0 {
            return None;
        }
        parse_state(&self.state)?;
        Some(self.state.clone())
    }
}
pub fn parse_state(v: &Value) -> Option<MissLedger> {
    let counts = [
        "requests",
        "expected",
        "surprises",
        "recached_tokens",
        "written_tokens",
        "writes_unknown",
        "answered_cached",
        "rewrites_pending",
    ];
    if v.as_object()?.len() != counts.len() + 5
        || counts.iter().any(|k| !nat(&v[*k]))
        || !scoped(v)
        || !["observed", "answered", "children", "last"]
            .iter()
            .all(|k| v.get(*k).is_some())
        || !(v["observed"].is_null()
            || matches!(
                v["observed"].as_str(),
                Some("hit" | "miss" | "first" | "unreported")
            ))
        || !valid_report(&v["last"])
    {
        return None;
    }
    let kids = &v["children"];
    if !kids.is_null()
        && (!exact(kids, &["expected", "surprises", "written_tokens", "last"])
            || ["expected", "surprises", "written_tokens"]
                .iter()
                .any(|k| !nat(&kids[*k]))
            || !valid_report(&kids["last"]))
    {
        return None;
    }
    let answered = if v["answered"].is_null() {
        vec![]
    } else {
        parse_facts(&v["answered"])?
    };
    Some(MissLedger {
        state: v.clone(),
        answered,
        pending: None,
        sequence: 0,
    })
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RequestFacts {
        pieces: Vec<serde_json::Value>,
        effort: Option<String>,
        thinking: Option<String>,
        sent_at: f64,
        clock_reason: Option<String>,
        clock_expired: bool,
        session_id: String => "",
        rewrites: i64 => 0,
        scope: String => "main",
        cache_key: String => "",
        upstream: Option<String> => null,
        route: String => "",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct MissReport {
        at: f64,
        kind: String,
        cause: String,
        confidence: String,
        read_tokens: i64,
        write_tokens: Option<i64>,
        prompt_tokens: i64,
        diverged_at: String,
    }
}

pub fn lookup_kind_codes(key: &str) -> Option<&'static str> {
    match key {
        "model" => Some("m"),
        "tools" => Some("t"),
        "system" => Some("s"),
        "user" => Some("u"),
        "assistant" => Some("a"),
        "tool" => Some("T"),
        "other" => Some("o"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body,
        output_config,
        reasoning,
        reasoning_effort,
        thinking,
    }
    Extra {
        reasoning,
        reasoning_effort,
    }
    Options {
        ttl,
    }
    Payload {
        children,
        expected || 0,
        last,
        observed,
        recached_tokens || 0,
        surprises || 0,
        writes_unknown || 0,
        written_tokens || 0,
    }
}

pub const BY_SESSION_CAP: usize = 512;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        at || 0,
        cause,
        confidence,
    }
}

crate::native::inputs::required! {
    Raw {
        answered,
        at,
        cause,
        children,
        clock_expired,
        clock_reason,
        confidence,
        digests,
        diverged_at,
        effort,
        kind,
        kinds,
        last,
        observed,
        prompt_tokens,
        read_tokens,
        rewrites,
        scope,
        sent_at,
        session_id,
        thinking,
        upstream,
        write_tokens,
    }
    State {
        answered,
        rewrites_pending,
    }
    Tally {
        expected,
        last,
        surprises,
        written_tokens,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Reasoning {
        enabled ["enabled"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Children {
        expected || 0,
        surprises || 0,
    }
    Holder {
        effort,
    }
    Reasoning {
        enabled,
    }
    Thinking {
        budget_tokens,
        type_field ["type"],
    }
}

crate::native::inputs::assign! {
    State {
        set_rewrites_pending ["rewrites_pending"],
    }
}

crate::native::inputs::checks! {
    Payload {
        observed_is_unreported ["observed"] eq => "unreported",
    }
}
