//! Passive prompt-cache clock. The caller supplies time, storage and route policy.
use super::prompt_cache_lifecycle::{
    economics::MIN_CACHEABLE_PREFIX_TOKENS, in_flight::ttl_seconds,
};
use super::prompt_cache_routes::{display_rule, normalize_base_url, route_key, RouteStore};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub const STORAGE_UNAVAILABLE: i64 = -1;
pub const PROVEN: &str = "proven";
pub const DECLARED: &str = "declared";
pub const ASSUMED: &str = "assumed";
pub const UNKNOWN: &str = "unknown";
pub type Route = [String; 3];
pub type CacheEvent = Value;
pub type CacheWindow = Value;
pub fn route(p: &str, url: &str, m: &str) -> Route {
    [p.into(), normalize_base_url(url), m.into()]
}
#[derive(Clone, PartialEq, Default)]
pub struct Witness {
    pub session_id: String,
    pub generation: Option<i64>,
    pub compression_count: u64,
    pub route: Route,
}
#[derive(Default)]
pub struct Policy<'a> {
    pub declared_spec: Option<&'a str>,
    pub ceiling: Option<&'a str>,
    pub local: bool,
    pub idle_end: Option<f64>,
    pub aggregator: bool,
}
fn list<'a>(o: &'a Value, k: &str) -> &'a [Value] {
    o[k].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn wire<'a>(o: &'a Value, k: &str) -> &'a Value {
    o.get(k).unwrap_or(&o["extra_body"][k])
}
pub fn attempt_facts(api: &Value, at: f64) -> Option<Value> {
    if !api.is_object() || !at.is_finite() || at < 0.0 {
        return None;
    }
    let m = list(api, "messages");
    let blocks = list(api, "system")
        .iter()
        .chain(m.iter().take(2))
        .chain(m.iter().rev().take(4))
        .chain(list(api, "tools").iter().rev().take(1));
    let marker = blocks
        .flat_map(|b| std::iter::once(b).chain(list(b, "content")))
        .filter(|p| p["cache_control"].is_object())
        .map(|p| {
            p["cache_control"]["ttl"]
                .as_str()
                .filter(|v| !v.is_empty())
                .unwrap_or("5m")
        })
        .min_by_key(|v| ttl_seconds(v).unwrap_or(0.0) as u64);
    Some(
        json!({"sent_at":at,"marker_ttl":marker,"openai_ttl":wire(api,"prompt_cache_options")["ttl"],"retention":wire(api,"prompt_cache_retention")}),
    )
}
pub fn response_upstream(response: &Value) -> Option<&str> {
    if let Some(p) = response["provider"].as_str().filter(|p| !p.is_empty()) {
        return Some(p);
    }
    let (p, _) = response["id"].as_str()?.split_once(['-', '_'])?;
    (!p.is_empty() && p.bytes().all(|b| b.is_ascii_alphabetic())).then_some(p)
}
pub fn upstream_switched(before: Option<&str>, after: Option<&str>) -> bool {
    before
        .zip(after)
        .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a != b)
}
pub fn classify_route(marked: bool, policy: &Policy<'_>) -> &'static str {
    if marked || policy.declared_spec == Some("anthropic_spec") {
        "anthropic_spec"
    } else {
        "openai_spec"
    }
}
fn verdict<'a>(
    class: &str,
    requested: Option<&'a str>,
    usage: &Value,
    ceiling: Option<&'a str>,
) -> (Vec<&'a str>, &'static str, String) {
    let mut tiers: Vec<&str> = ["5m", "30m", "1h", "12h"]
        .into_iter()
        .filter(|k| usage["cache_write_by_ttl"][*k].as_u64().unwrap_or(0) > 0)
        .collect();
    if class == "openai_spec" {
        return if tiers.is_empty() {
            (vec!["30m"], DECLARED, "openai_spec_30m".into())
        } else {
            (tiers, PROVEN, "openai_write_tier".into())
        };
    }
    let proven = !tiers.is_empty();
    if !proven {
        let Some(t) = requested.filter(|k| ttl_seconds(k).is_some()) else {
            return (vec![], UNKNOWN, "runtime_tier_unreported".into());
        };
        tiers.push(t);
    }
    if let Some(cap) = ceiling.filter(|k| ttl_seconds(k).is_some()) {
        if !proven || tiers.iter().any(|t| ttl_seconds(t) > ttl_seconds(cap)) {
            for t in &mut tiers {
                if ttl_seconds(t) > ttl_seconds(cap) {
                    *t = cap;
                }
            }
            tiers.dedup();
            return (tiers, DECLARED, format!("route_ceiling_{cap}"));
        }
    }
    if proven {
        (tiers, PROVEN, "anthropic_usage_split".into())
    } else {
        (tiers, DECLARED, "anthropic_requested".into())
    }
}
fn requested<'a>(attempt: &'a Value, class: &str) -> Option<&'a str> {
    attempt["marker_ttl"].as_str().or_else(|| {
        if class == "openai_spec" {
            attempt["openai_ttl"].as_str()
        } else {
            None
        }
    })
}
pub fn requested_cache_tier(api: &Value, policy: &Policy<'_>) -> Option<String> {
    let a = attempt_facts(api, 0.0)?;
    let c = classify_route(a["marker_ttl"].is_string(), policy);
    verdict(c, requested(&a, c), &Value::Null, policy.ceiling)
        .0
        .last()
        .map(|s| s.to_string())
}
pub fn declared_write_tier(e: &Value, policy: &Policy<'_>) -> Option<String> {
    let c = e["route_class"].as_str()?;
    if !matches!(c, "anthropic_spec" | "openai_spec") {
        return None;
    }
    verdict(c, e["requested_ttl"].as_str(), &Value::Null, policy.ceiling)
        .0
        .last()
        .map(|s| s.to_string())
}
fn invalid(e: &Value, w: &Witness, stored: bool) -> Option<&'static str> {
    if e["session_id"]
        .as_str()
        .is_some_and(|s| !s.is_empty() && s != w.session_id)
    {
        return Some("session_rotated");
    }
    let generation = e["generation"].as_i64();
    if [generation, w.generation].contains(&Some(STORAGE_UNAVAILABLE)) {
        return Some("storage_unavailable");
    }
    if w.generation.is_some() && generation != w.generation {
        return Some("compacted");
    }
    if !stored
        && e.get("compression_mark")
            .and_then(Value::as_u64)
            .is_some_and(|n| n != w.compression_count)
    {
        return Some("compacted");
    }
    if w.route.iter().enumerate().any(|(i, s)| {
        !(stored && (s.is_empty() || (i == 0 && e["route"][i] == "custom")))
            && e["route"][i] != s.as_str()
    }) {
        return Some("route_changed");
    }
    None
}
fn rank(s: &str) -> usize {
    [UNKNOWN, ASSUMED, DECLARED, PROVEN]
        .iter()
        .position(|v| *v == s)
        .unwrap_or(0)
}
fn count(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}
pub struct Observation<'a> {
    pub witness: &'a Witness,
    pub destination: &'a Route,
    pub policy: &'a Policy<'a>,
    pub usage: &'a Value,
    pub attempt: &'a Value,
    pub upstream: Option<&'a str>,
    pub now: f64,
}
pub fn record_cache_response(
    previous: Option<&CacheEvent>,
    o: &Observation<'_>,
    routes: &mut RouteStore,
) -> Option<CacheEvent> {
    let (a, w, p, u, d) = (o.attempt, o.witness, o.policy, o.usage, o.destination);
    let at = a["sent_at"].as_f64().unwrap_or(o.now);
    if !at.is_finite() || !o.now.is_finite() || at < 0.0 {
        return None;
    }
    let read = count(u, "cache_read_tokens");
    let write = count(u, "cache_write_tokens");
    let touched = read > 0 || write > 0;
    let marked = a["marker_ttl"].is_string();
    let class = classify_route(marked, p);
    let req = requested(a, class);
    let prev = previous.filter(|e| {
        e["confidence"] != UNKNOWN
            && invalid(e, w, false).is_none()
            && e["destination"] == json!(d)
            && (!touched || e["route_class"] == class)
    });
    if prev.is_some_and(|e| e["sent_at"].as_f64().is_some_and(|t| at < t)) {
        return None;
    }
    let before = prev.and_then(|e| e["upstream"].as_str());
    if !upstream_switched(before, o.upstream)
        && (touched
            || (!p.aggregator
                && prev.is_some_and(|e| {
                    count(u, "prompt_tokens")
                        >= MIN_CACHEABLE_PREFIX_TOKENS.max(count(e, "read_tokens"))
                })))
    {
        routes.observe(
            &route_key(&d[0], &d[1], &d[2], marked),
            read,
            write,
            prev.and_then(|e| e["sent_at"].as_f64()).map(|t| at - t),
            prev.and_then(|e| e["tier"].as_str()).and_then(ttl_seconds),
            o.now,
            a["replay"] == true,
            &w.session_id,
        );
    }
    if !touched && p.idle_end.is_none() {
        return None;
    }
    let (tiers, mut confidence, mut reason) = verdict(class, req, u, p.ceiling);
    let mut coverage = BTreeMap::<String, f64>::new();
    if let Some(map) = prev
        .filter(|_| read > 0)
        .and_then(|e| e["coverage"].as_object())
    {
        for (k, v) in map {
            if let Some((deadline, duration)) = v.as_f64().filter(|x| *x > at).zip(ttl_seconds(k)) {
                coverage.insert(
                    k.clone(),
                    if class == "openai_spec" {
                        deadline.max(at + 1800.0)
                    } else {
                        at + duration
                    },
                );
            }
        }
    }
    let carried = !coverage.is_empty();
    if write > 0 || !carried {
        for t in tiers {
            let end = at + ttl_seconds(t)?;
            coverage
                .entry(t.into())
                .and_modify(|x| *x = x.min(end))
                .or_insert(end);
        }
    }
    let tier = coverage
        .iter()
        .min_by(|a, b| a.1.total_cmp(b.1))
        .map(|(k, _)| k);
    let mut guaranteed = coverage.values().copied().reduce(f64::min);
    let mut estimated = coverage.values().copied().reduce(f64::max);
    if let Some(mut end) = estimated {
        if p.local && p.declared_spec.is_none() {
            estimated = p.idle_end.filter(|v| v.is_finite());
        } else {
            if (marked || class == "openai_spec") && a["retention"] == "24h" {
                end = end.max(at + 86400.0);
            }
            if let Some(old) = prev
                .filter(|_| carried)
                .and_then(|e| e["estimated_until"].as_f64())
            {
                end = end.max(old);
            }
            estimated = Some(end);
        }
        if let Some(end) = estimated {
            guaranteed = guaranteed.map(|g| g.min(end));
        }
    }
    if let Some(e) = prev.filter(|_| carried) {
        let old = match e["confidence"].as_str() {
            Some(PROVEN) => PROVEN,
            Some(DECLARED) => DECLARED,
            Some(ASSUMED) => ASSUMED,
            _ => UNKNOWN,
        };
        if write == 0 || rank(old) < rank(confidence) {
            confidence = old;
        }
        if write == 0 {
            reason = e["reason"].as_str().unwrap_or("").into();
        }
    }
    if coverage.is_empty() {
        confidence = UNKNOWN;
    }
    Some(
        json!({"route":w.route,"destination":d,"route_class":class,"requested_ttl":req,
        "sent_at":at,"read_tokens":read,"write_tokens":write,"tier":tier,"confidence":confidence,
        "reason":reason,"coverage":coverage,"guaranteed_until":guaranteed,"estimated_until":estimated,
        "session_id":w.session_id,"generation":w.generation,"upstream":o.upstream,"compression_mark":w.compression_count}),
    )
}
pub fn record_unobserved_cache_response(
    w: &Witness,
    u: &Value,
    reason: &str,
    at: f64,
) -> Option<Value> {
    let (r, t) = (
        count(u, "cache_read_tokens"),
        count(u, "cache_write_tokens"),
    );
    (at.is_finite() && (r>0||t>0)).then(||json!({"route":w.route,"destination":w.route,"route_class":"unobserved",
        "requested_ttl":null,"sent_at":at,"read_tokens":r,"write_tokens":t,"tier":null,"confidence":UNKNOWN,"reason":reason,
        "session_id":w.session_id,"generation":w.generation,"coverage":{},"compression_mark":w.compression_count}))
}
pub fn event_to_json(event: &CacheEvent) -> String {
    let mut stored = event.clone();
    if let Some(obj) = stored.as_object_mut() {
        obj.remove("compression_mark");
    }
    stored.to_string()
}
pub fn event_from_json(raw: &str) -> Option<CacheEvent> {
    let mut e: Value = serde_json::from_str(raw).ok()?;
    for k in ["route", "destination"] {
        let a = e[k].as_array()?;
        if a.len() != 3 || !a.iter().all(Value::is_string) {
            return None;
        }
        let url = normalize_base_url(a[1].as_str()?);
        e[k][1] = json!(url);
    }
    let class = match e["route_class"].as_str()? {
        "openai_ttl" | "openai_retention" | "implicit" | "openai_spec" => "openai_spec",
        "route_ceiling" | "anthropic_native" | "openrouter_claude" | "anthropic_gateway"
        | "anthropic_spec" => "anthropic_spec",
        "unobserved" => "unobserved",
        _ => return None,
    };
    e["route_class"] = json!(class);
    if !matches!(
        e["confidence"].as_str()?,
        PROVEN | DECLARED | ASSUMED | UNKNOWN
    ) || !e["reason"].is_string()
        || e["sent_at"].as_f64()? < 0.0
        || !e["read_tokens"].is_u64()
        || !e["write_tokens"].is_u64()
        || e.get("session_id").is_some_and(|x| !x.is_string())
        || (!e["generation"].is_null() && !e["generation"].is_i64())
        || (!e["tier"].is_null() && e["tier"].as_str().and_then(ttl_seconds).is_none())
    {
        return None;
    }
    for k in ["estimated_until", "guaranteed_until"] {
        if !e[k].is_null() && !e[k].is_number() {
            return None;
        }
    }
    if let Some(v) = e.get("coverage") {
        if !v
            .as_object()?
            .iter()
            .all(|(k, d)| ttl_seconds(k).is_some() && d.is_number())
        {
            return None;
        }
    }
    Some(e)
}
pub fn restore_cache_clock(
    stored: &Value,
    w: &Witness,
    requested_ttl: Option<&str>,
    policy: &Policy<'_>,
) -> Option<CacheEvent> {
    if w.session_id.is_empty() {
        return None;
    }
    if let Some(mut e) = stored["clock"].as_str().and_then(event_from_json) {
        if e["session_id"].as_str().unwrap_or("").is_empty() {
            e["session_id"] = json!(w.session_id);
        }
        e["compression_mark"] = json!(w.compression_count);
        return Some(e);
    }
    let at = stored["last_assistant_at"].as_f64()?;
    let class = classify_route(requested_ttl.is_some(), policy);
    let (tiers, _, reason) = verdict(class, requested_ttl, &Value::Null, policy.ceiling);
    let tier = tiers.last().copied();
    let end = tier.and_then(ttl_seconds).map(|d| at + d);
    Some(
        json!({"route":w.route,"destination":w.route,"route_class":class,"requested_ttl":requested_ttl,
        "sent_at":at,"read_tokens":0,"write_tokens":0,"tier":tier,"coverage":{},"guaranteed_until":null,
        "confidence":if end.is_some(){ASSUMED}else{UNKNOWN},"reason":format!("restored_from_transcript:{reason}"),
        "estimated_until":end,"session_id":w.session_id,"generation":stored["generation"],"compression_mark":w.compression_count}),
    )
}
fn window(e: &Value, w: &Witness, stored: bool) -> CacheWindow {
    let reason = invalid(e, w, stored);
    if reason.is_some()
        || e["confidence"] == UNKNOWN
        || (e["estimated_until"].is_null() && e["guaranteed_until"].is_null())
    {
        return json!({"confidence":UNKNOWN,"reason":reason.or_else(||e["reason"].as_str()),"refreshed_at":e["sent_at"],
            "coverage":{},"tier":null,"guaranteed_until":null,"estimated_until":null});
    }
    json!({"confidence":e["confidence"],"reason":e["reason"],"refreshed_at":e["sent_at"],"coverage":e["coverage"],
        "tier":e["tier"],"guaranteed_until":e["guaranteed_until"],"estimated_until":e["estimated_until"]})
}
pub fn cache_window(e: &CacheEvent, w: &Witness) -> CacheWindow {
    window(e, w, false)
}
pub fn stored_cache_window(raw: &str, w: &Witness) -> Option<CacheWindow> {
    Some(window(&event_from_json(raw)?, w, true))
}
pub fn cache_window_payload(
    mut view: CacheWindow,
    rule: Option<&str>,
    tier_pending: bool,
) -> Value {
    view["learned"] = json!(rule.map(display_rule));
    view["tier_pending"] = json!(tier_pending);
    view["warming_off"] = json!(true);
    view
}
pub fn cache_certainly_warm(view: &CacheWindow, now: f64) -> bool {
    view["guaranteed_until"]
        .as_f64()
        .is_some_and(|end| now < end)
}
pub fn cache_certainly_cold(view: &CacheWindow, now: f64) -> bool {
    view["confidence"] != UNKNOWN
        && view["estimated_until"]
            .as_f64()
            .is_some_and(|end| now >= end)
}
pub fn prompt_cache_is_cold(view: &CacheWindow, in_flight: Option<f64>, now: f64) -> bool {
    view["reason"] == "route_changed"
        || (in_flight.is_none()
            && matches!(view["confidence"].as_str(), Some(PROVEN | DECLARED))
            && cache_certainly_cold(view, now))
}
pub fn prompt_cache_warm_until(
    view: &CacheWindow,
    in_flight: Option<f64>,
    request_out_end: Option<f64>,
) -> Option<f64> {
    if view["confidence"] == UNKNOWN {
        return matches!(
            view["reason"].as_str()?,
            "compacted" | "route_changed" | "session_rotated"
        )
        .then_some(0.0);
    }
    let mut end = view["estimated_until"].as_f64()?;
    if let Some(at) = in_flight {
        end = end.max(at + view["tier"].as_str().and_then(ttl_seconds).unwrap_or(0.0));
    }
    if end > 0.0 {
        end = end.max(request_out_end.unwrap_or(0.0));
    }
    Some(end)
}
pub fn stored_prompt_cache_warm_until(raw: &str, w: &Witness) -> Option<f64> {
    prompt_cache_warm_until(&stored_cache_window(raw, w)?, None, None)
}
pub fn prompt_cache_time_left(end: f64, now: f64) -> String {
    let m = (end - now) as u64 / 60;
    match (m / 60, m % 60) {
        (0, 0) => "<1m".into(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}
pub fn render_prompt_cache_line(view: &CacheWindow, now: f64) -> Value {
    let warm = cache_certainly_warm(view, now);
    let key = if view["confidence"] == UNKNOWN || (!warm && view["estimated_until"].is_null()) {
        match view["reason"].as_str() {
            Some("session_rotated" | "compacted" | "route_changed") => "cache_unknown_moved",
            Some("runtime_tier_unreported" | "codex_app_server") => "cache_unknown_runtime",
            Some("storage_unavailable") => "cache_unknown_storage",
            _ => "cache_unknown_route",
        }
    } else if warm {
        "cache_warm"
    } else if cache_certainly_cold(view, now) {
        "cache_expired"
    } else {
        "cache_maybe_warm"
    };
    let until = view[if warm {
        "guaranteed_until"
    } else {
        "estimated_until"
    }]
    .as_f64();
    json!({"key":format!("gateway.context.{key}"),"until":until,"remaining_seconds":until.map(|x|x-now),"window":view})
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Ctx {
        route_class: String,
        requested_ttl: Option<String>,
        retention: Option<String>,
        write_tiers: std::collections::BTreeMap<String, i64>,
        write_tokens: i64,
        ceiling: Option<String>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Verdict {
        tiers: Vec<String>,
        confidence: String,
        reason: String,
    }
}

crate::native::patterns::compiled!(ID_FAMILY_PATTERN, r#"^([A-Za-z]+)[-_]"#);

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body,
    }
    Options {
        ttl,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        content,
    }
    Data {
        route_class,
    }
    Part {
        cache_control,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    MoaRoute {
        api_mode || "",
        base_url || "",
        model,
        provider,
    }
}

crate::native::inputs::required! {
    Data {
        destination,
        route,
    }
    Stored {
        last_assistant_at,
    }
    Window {
        guaranteed_until,
        learned,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Attempt {
        marker_ttl,
        openai_ttl,
        replay,
        retention,
        sent_at,
    }
    Marker {
        ttl || "5m",
    }
    Stored {
        clock,
        generation,
        last_assistant_at,
    }
    Window {
        confidence,
        estimated_until,
        learned,
        reason || "",
        tier || "",
        tier_pending,
        warming_off,
    }
}

crate::native::inputs::assign! {
    Data {
        set_route_class ["route_class"],
    }
}

crate::native::inputs::checks! {
    Attempt {
        has_replay ["replay"] truthy,
        marker_ttl_is_not_null ["marker_ttl"] ne => null,
    }
    Window {
        has_learned ["learned"] truthy,
        has_tier_pending ["tier_pending"] truthy,
    }
}
