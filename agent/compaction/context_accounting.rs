//! Provider usage prices a verified transcript prefix. Only the new suffix
//! is estimated locally. The cached message values never enter persistence.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

pub const USAGE_ANCHOR_MODEL_CONFIG_KEY: &str = "_usage_anchor";
pub const CONTEXT_ROUTE_MODEL_CONFIG_KEY: &str = "_context_route";
pub const DEFAULT_IMAGE_TOKEN_COST: usize = 1500;
const FINGERPRINT_KEYS: [&str; 5] = [
    "role",
    "content",
    "api_content",
    "tool_call_id",
    "tool_calls",
];

/// Compact, recursively sorted JSON with Python-compatible ASCII escaping.
fn canonical(v: &Value, out: &mut String) {
    use std::fmt::Write;
    match v {
        Value::Array(items) => {
            out.push('[');
            for (i, value) in items.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                canonical(value, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (key, value)) in map
                .iter()
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .enumerate()
            {
                if i != 0 {
                    out.push(',');
                }
                canonical(&Value::String(key.clone()), out);
                out.push(':');
                canonical(value, out);
            }
            out.push('}');
        }
        Value::String(_) => {
            for ch in v.to_string().chars() {
                if ch < '\u{7f}' {
                    out.push(ch);
                } else {
                    for unit in ch.encode_utf16(&mut [0; 2]).iter() {
                        let _ = write!(out, "\\u{unit:04x}");
                    }
                }
            }
        }
        Value::Number(n) if n.is_f64() => {
            let raw = format!("{:?}", n.as_f64().unwrap());
            if let Some((mantissa, exponent)) = raw.split_once('e') {
                let exp = exponent.parse::<i32>().unwrap_or_default();
                let _ = write!(out, "{mantissa}e{exp:+03}");
            } else {
                out.push_str(&raw);
            }
        }
        _ => out.push_str(&v.to_string()),
    }
}

fn digest(v: &Value) -> String {
    let mut text = String::new();
    canonical(v, &mut text);
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn payload(msg: &Value) -> Option<Value> {
    let map = msg.as_object()?;
    let fields = FINGERPRINT_KEYS
        .iter()
        .filter_map(|key| {
            let value = map.get(*key).filter(|value| !value.is_null())?;
            Some(((*key).to_owned(), value.clone()))
        })
        .collect();
    Some(Value::Object(fields))
}

pub fn message_fingerprint(msg: &Value) -> Option<String> {
    Some(digest(&payload(msg)?))
}

struct PricedPrefix {
    digest: String,
    fingerprints: Vec<String>,
    rows: Vec<Value>,
}

fn price_prefix(rows: &[Value], old: Option<&PricedPrefix>) -> Option<PricedPrefix> {
    if rows.is_empty() {
        return None;
    }
    let rows = rows.iter().map(payload).collect::<Option<Vec<_>>>()?;
    let fingerprints: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            old.filter(|cached| cached.rows.get(i) == Some(row))
                .map(|known| known.fingerprints[i].clone())
                .unwrap_or_else(|| digest(row))
        })
        .collect();
    let pairs = rows
        .iter()
        .zip(&fingerprints)
        .map(|(row, fp)| json!([row["role"], fp]))
        .collect();
    Some(PricedPrefix {
        digest: digest(&Value::Array(pairs)),
        fingerprints,
        rows,
    })
}

#[derive(Clone)]
pub struct UsageAnchor {
    data: Value,
    priced: Option<Arc<PricedPrefix>>,
}

fn integer(v: &Value) -> Option<usize> {
    if v.is_null() {
        return Some(0);
    }
    if let Some(n) = v.as_u64() {
        return usize::try_from(n).ok();
    }
    if let Some(n) = v.as_i64() {
        return usize::try_from(n.max(0)).ok();
    }
    if let Some(n) = v.as_f64() {
        return (n < usize::MAX as f64).then_some(n.max(0.) as usize);
    }
    let input = v.as_str()?.trim();
    if input.is_empty() {
        return Some(0);
    }
    usize::try_from(input.parse::<i128>().ok()?.max(0)).ok()
}

impl UsageAnchor {
    pub fn from_value(raw: &Value) -> Option<Self> {
        let prompt = integer(&raw["prompt_tokens"]).filter(|n| *n > 0)?;
        let completion = integer(&raw["completion_tokens"])?;
        let count = integer(&raw["base_count"]).filter(|n| *n > 0)?;
        let last = raw["base_last_fp"].as_str().filter(|v| !v.is_empty())?;
        let prefix = raw["base_prefix_fp"].as_str().filter(|v| !v.is_empty())?;
        let mut data = json!({
            "prompt_tokens":prompt, "completion_tokens":completion, "base_count":count,
            "base_last_role":raw["base_last_role"].as_str(), "base_last_fp":last, "base_prefix_fp":prefix,
        });
        if raw["prompt_only"] == true {
            data["prompt_only"] = true.into();
        }
        Some(Self { data, priced: None })
    }

    pub fn serialize(&self) -> Value {
        self.data.clone()
    }

    pub fn base_count(&self) -> usize {
        integer(&self.data["base_count"]).unwrap_or_default()
    }

    pub fn matches(&self, messages: &[Value]) -> bool {
        let Some(rows) = messages.get(..self.base_count()) else {
            return false;
        };
        let Some(last) = rows.last() else {
            return false;
        };
        if !last.is_object() || last["role"] != self.data["base_last_role"] {
            return false;
        }
        if let Some(known) = &self.priced {
            if rows.len() == known.rows.len()
                && rows.iter().zip(&known.rows).all(|(row, old)| {
                    row.is_object() && FINGERPRINT_KEYS.iter().all(|key| row[*key] == old[*key])
                })
            {
                return true;
            }
        }
        let Some(priced) = price_prefix(rows, self.priced.as_deref()) else {
            return false;
        };
        self.data["base_last_fp"].as_str() == priced.fingerprints.last().map(String::as_str)
            && self.data["base_prefix_fp"] == priced.digest
    }
}

pub fn capture_usage_anchor(
    prompt_tokens: usize,
    completion_tokens: usize,
    messages: &[Value],
    previous: Option<&UsageAnchor>,
) -> Option<UsageAnchor> {
    if prompt_tokens == 0 {
        return None;
    }
    let priced = price_prefix(messages, previous.and_then(|p| p.priced.as_deref()))?;
    let data = json!({
        "prompt_tokens": prompt_tokens, "completion_tokens": completion_tokens, "base_count": messages.len(),
        "base_last_role": messages.last()?["role"], "base_last_fp": priced.fingerprints.last()?,
        "base_prefix_fp": priced.digest,
    });
    Some(UsageAnchor {
        data,
        priced: Some(Arc::new(priced)),
    })
}

pub fn unpriced_delta<'a>(messages: &'a [Value], anchor: &UsageAnchor) -> &'a [Value] {
    let delta = messages.get(anchor.base_count()..).unwrap_or_default();
    if anchor.data["prompt_only"] != true && delta.first().is_some_and(|m| m["role"] == "assistant")
    {
        &delta[1..]
    } else {
        delta
    }
}

pub fn anchored_reading_with(
    messages: &[Value],
    anchor: &UsageAnchor,
    estimate: impl FnOnce(&[Value]) -> usize,
) -> Option<(usize, &'static str)> {
    if !anchor.matches(messages) {
        return None;
    }
    let total = integer(&anchor.data["prompt_tokens"])?
        .checked_add(integer(&anchor.data["completion_tokens"])?)?;
    let delta = unpriced_delta(messages, anchor);
    if delta.is_empty() {
        Some((total, "provider_usage"))
    } else {
        Some((
            total.checked_add(estimate(delta))?,
            "provider_usage_plus_estimate",
        ))
    }
}

fn estimate(rows: &[Value]) -> usize {
    super::session::rough_tokens(rows, current_image_token_cost())
}

pub fn anchored_reading(messages: &[Value], anchor: &UsageAnchor) -> Option<(usize, &'static str)> {
    anchored_reading_with(messages, anchor, estimate)
}

pub fn anchored_context_tokens(messages: &[Value], anchor: &UsageAnchor) -> Option<usize> {
    anchored_reading(messages, anchor).map(|r| r.0)
}

pub fn repriced_usage_anchor_with(
    anchor: &UsageAnchor,
    before: &[Value],
    after: &[Value],
    estimate: impl Fn(&[Value]) -> usize,
) -> Option<UsageAnchor> {
    if before.len() != after.len() || !anchor.matches(before) {
        return None;
    }
    let base = anchor.base_count();
    let removed = estimate(&before[..base]).checked_sub(estimate(&after[..base]))?;
    let prompt = integer(&anchor.data["prompt_tokens"])?.checked_sub(removed)?;
    let mut adjusted = capture_usage_anchor(
        prompt,
        integer(&anchor.data["completion_tokens"])?,
        &after[..base],
        Some(anchor),
    )?;
    if anchor.data["prompt_only"] == true {
        adjusted.data["prompt_only"] = true.into();
    }
    Some(adjusted)
}

pub fn repriced_usage_anchor(
    anchor: &UsageAnchor,
    before: &[Value],
    after: &[Value],
) -> Option<UsageAnchor> {
    repriced_usage_anchor_with(anchor, before, after, estimate)
}

#[derive(Clone, Debug, Default)]
pub struct Route {
    pub model: String,
    pub provider: String,
    pub base_url: String,
    pub window: usize,
    pub configured: Option<usize>,
    pub confirmed: bool,
    pub defaulted: bool,
}

pub fn is_context_pinned(window: usize, configured: Option<usize>) -> bool {
    window > 0 && configured == Some(window)
}

pub fn context_pin_suffix(window: usize, configured: Option<usize>) -> &'static str {
    if is_context_pinned(window, configured) {
        " (pinned)"
    } else {
        ""
    }
}

pub fn is_fallback_context_length(route: &Route) -> bool {
    route.window > 0 && !route.model.is_empty() && route.defaulted
}

pub fn context_window_marker(route: &Route) -> &'static str {
    if is_context_pinned(route.window, route.configured) {
        "pinned"
    } else if is_fallback_context_length(route) {
        "fallback"
    } else {
        ""
    }
}

pub fn context_window_suffix(route: &Route) -> &'static str {
    match context_window_marker(route) {
        "pinned" => " (pinned)",
        "fallback" => " (fallback)",
        _ => "",
    }
}

pub fn agent_context_marker(agent: &AccountingState) -> &'static str {
    context_window_marker(&agent.route)
}
pub fn agent_context_suffix(agent: &AccountingState) -> &'static str {
    context_window_suffix(&agent.route)
}

/// All metadata comes from the host's selected routes and local cache.
#[derive(Default)]
pub struct WindowCatalog {
    pub known_providers: HashSet<String>,
    pub endpoints: HashMap<(String, String), usize>,
    pub metadata: HashMap<String, usize>,
    pub defaults: Vec<(String, usize)>,
}

fn model_name<'a>(model: &'a str, catalog: &WindowCatalog) -> &'a str {
    let Some((prefix, suffix)) = model.split_once(':') else {
        return model;
    };
    if model.starts_with("http")
        || !catalog
            .known_providers
            .contains(&prefix.trim().to_lowercase())
    {
        return model;
    }
    let tag = suffix.trim().to_lowercase();
    let tagged = [
        "latest", "stable", "instruct", "chat", "coder", "vision", "text",
    ]
    .iter()
    .any(|p| tag.starts_with(*p))
        || ["q", "f", "fp"].iter().any(|p| {
            tag.strip_prefix(*p)
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        })
        || tag
            .split_once('b')
            .is_some_and(|(size, _)| size.parse::<f64>().is_ok());
    if tagged {
        model
    } else {
        suffix
    }
}

pub fn advertised_context_length(
    model: &str,
    base_url: &str,
    catalog: &WindowCatalog,
) -> Option<usize> {
    let model = model_name(model, catalog);
    if model.is_empty() {
        return None;
    }
    if !base_url.is_empty() {
        if let Some(n) = catalog
            .endpoints
            .get(&(model.into(), base_url.into()))
            .copied()
            .filter(|n| *n > 0)
        {
            return Some(n);
        }
    }
    if let Some(n) = catalog.metadata.get(model).copied().filter(|n| *n > 0) {
        return Some(n);
    }
    let normalized = model.to_lowercase().replace('.', "-");
    catalog
        .defaults
        .iter()
        .rev()
        .filter(|(key, n)| {
            !key.is_empty() && *n > 0 && normalized.contains(key.replace('.', "-").as_str())
        })
        .max_by_key(|(key, _)| key.len())
        .map(|(_, n)| *n)
}

pub fn warn_once_on_pin_disagreement(
    model: &str,
    base_url: &str,
    configured: Option<usize>,
    catalog: &WindowCatalog,
) -> bool {
    static WARNED: OnceLock<Mutex<HashSet<(String, usize)>>> = OnceLock::new();
    let Some(pin) = configured.filter(|n| *n > 0) else {
        return false;
    };
    let Some(other) = advertised_context_length(model, base_url, catalog) else {
        return false;
    };
    if pin == other
        || !WARNED
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert((model.to_owned(), pin))
    {
        return false;
    }
    eprintln!("model.context_length pins {model} at {pin} tokens but the provider advertises {other}. Remove model.context_length from config.yaml to use the advertised window.");
    true
}

pub fn configured_context_length_for_runtime(
    route: &Route,
    custom: impl FnOnce(&str, &str) -> Option<usize>,
) -> Option<usize> {
    route
        .configured
        .or_else(|| custom(&route.model, &route.base_url))
}

pub trait UsageStore {
    fn get_model_config_value(&self, session: &str, key: &str) -> Result<Value, String>;
    fn patch_model_config(&self, session: &str, patch: Value) -> Result<(), String>;
}

#[derive(Default)]
pub struct AccountingState {
    pub session_id: String,
    pub route: Route,
    pub persist_disabled: bool,
    pub usage_anchor: Option<Arc<UsageAnchor>>,
    pub current_response_anchor: Option<Arc<UsageAnchor>>,
    pub turn_base_usage_anchor: Option<Arc<UsageAnchor>>,
    pub media_digests: Option<Value>,
}

pub fn persist_usage_anchor(
    state: &AccountingState,
    store: &dyn UsageStore,
    anchor: Option<&UsageAnchor>,
    reading: bool,
) {
    if state.persist_disabled || state.session_id.is_empty() {
        return;
    }
    let mut patch = json!({});
    patch[USAGE_ANCHOR_MODEL_CONFIG_KEY] = anchor.map_or(Value::Null, UsageAnchor::serialize);
    let route = &state.route;
    if reading && anchor.is_some_and(|a| a.data["prompt_only"] != true) && !route.model.is_empty() {
        let mut fields =
            json!({"model":route.model,"provider":route.provider,"base_url":route.base_url});
        if route.confirmed && route.window > 0 && context_window_marker(route).is_empty() {
            fields["context_length"] = json!(route.window);
        }
        patch[CONTEXT_ROUTE_MODEL_CONFIG_KEY] = fields;
    }
    let _ = store.patch_model_config(&state.session_id, patch);
}

pub fn set_usage_anchor(
    state: &mut AccountingState,
    store: Option<&dyn UsageStore>,
    anchor: Option<Arc<UsageAnchor>>,
    turn_base: bool,
    reading: bool,
) {
    if anchor.is_none() {
        state.current_response_anchor = None;
        state.media_digests = None;
    }
    if turn_base || anchor.is_none() {
        state.turn_base_usage_anchor = anchor.clone();
    }
    state.usage_anchor = anchor;
    if let Some(store) = store {
        persist_usage_anchor(state, store, state.usage_anchor.as_deref(), reading);
    }
}

pub fn release_discarded_reply(
    state: &mut AccountingState,
    store: Option<&dyn UsageStore>,
    messages: &[Value],
) {
    let Some(anchor) = &state.usage_anchor else {
        return;
    };
    if !state
        .current_response_anchor
        .as_ref()
        .is_some_and(|a| Arc::ptr_eq(a, anchor))
        || anchor.base_count() != messages.len()
        || !anchor.matches(messages)
    {
        return;
    }
    let base = state
        .turn_base_usage_anchor
        .as_ref()
        .is_some_and(|a| Arc::ptr_eq(a, anchor));
    let mut released = anchor.as_ref().clone();
    released.data["completion_tokens"] = json!(0);
    released.data["prompt_only"] = json!(true);
    set_usage_anchor(state, store, Some(Arc::new(released)), base, true);
}

fn read_anchor(store: &dyn UsageStore, id: &str) -> Option<UsageAnchor> {
    if id.is_empty() {
        return None;
    }
    UsageAnchor::from_value(
        &store
            .get_model_config_value(id, USAGE_ANCHOR_MODEL_CONFIG_KEY)
            .ok()?,
    )
}

pub fn restore_usage_anchor(
    state: &mut AccountingState,
    store: &dyn UsageStore,
    history: &[Value],
) {
    if state.persist_disabled || state.usage_anchor.is_some() {
        return;
    }
    let Some(mut anchor) = read_anchor(store, &state.session_id) else {
        return;
    };
    if anchor.matches(history) {
        anchor.priced = price_prefix(&history[..anchor.base_count()], None).map(Arc::new);
        state.usage_anchor = Some(Arc::new(anchor));
    } else {
        persist_usage_anchor(state, store, None, false);
    }
}

pub fn persisted_anchor_tokens(
    store: &dyn UsageStore,
    id: &str,
    messages: &[Value],
) -> Option<usize> {
    anchored_context_tokens(messages, &read_anchor(store, id)?)
}

thread_local! {
    static IMAGE_COST: Cell<Option<usize>> = const { Cell::new(None) };
}

pub fn current_image_token_cost() -> usize {
    IMAGE_COST.get().unwrap_or(DEFAULT_IMAGE_TOKEN_COST)
}

pub fn image_cost_context<R>(cost: Option<usize>, run: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            IMAGE_COST.set(self.0);
        }
    }
    let _restore = Restore(IMAGE_COST.replace(cost));
    run()
}

type Prices = BTreeMap<String, usize>;
fn learned() -> &'static Mutex<HashMap<PathBuf, Prices>> {
    static TABLES: OnceLock<Mutex<HashMap<PathBuf, Prices>>> = OnceLock::new();
    TABLES.get_or_init(Default::default)
}

fn route_key(model: &str, base_url: &str) -> String {
    let url = base_url.trim();
    let authority = url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url.trim_start_matches('/'))
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    let host = if let Some(ipv6) = authority.strip_prefix('[') {
        ipv6.split_once(']')
            .map(|(host, _)| host)
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    format!("{model}@{}", host.to_ascii_lowercase())
}

fn cache_path(home: &Path) -> PathBuf {
    home.canonicalize()
        .unwrap_or_else(|_| home.to_owned())
        .join("cache")
        .join("image_token_costs.json")
}

fn read_prices(path: &Path) -> Prices {
    if path.is_symlink() || !path.is_file() || path.parent().is_some_and(Path::is_symlink) {
        return Prices::new();
    }
    let Some(Value::Object(values)) = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Prices::new();
    };
    values
        .into_iter()
        .filter_map(|(k, v)| {
            let n = v.as_u64().filter(|n| (64..=32_768).contains(n))?;
            Some((k, n as usize))
        })
        .collect()
}

fn write_prices(path: &Path, prices: &Prices) -> io::Result<()> {
    use std::hash::{BuildHasher, RandomState};
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if dir.is_symlink() || path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut dirs = fs::DirBuilder::new();
    let mut opts = fs::OpenOptions::new();
    dirs.recursive(true);
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        dirs.mode(0o700);
        opts.mode(0o600);
    }
    dirs.create(dir)?;
    let tmp = path.with_extension(format!("{:x}.tmp", RandomState::new().hash_one(path)));
    let mut file = opts.open(&tmp)?;
    let saved = (|| {
        serde_json::to_writer(&mut file, prices).map_err(io::Error::other)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if saved.is_err() {
        let _ = fs::remove_file(tmp);
    }
    saved
}

pub fn learned_image_token_cost(home: &Path, model: &str, base_url: &str) -> usize {
    let path = cache_path(home);
    let mut tables = learned().lock().unwrap();
    let prices = tables
        .entry(path.clone())
        .or_insert_with(|| read_prices(&path));
    prices
        .get(&route_key(model, base_url))
        .copied()
        .unwrap_or(DEFAULT_IMAGE_TOKEN_COST)
}

pub fn bind_image_token_cost(home: &Path, route: &Route) {
    IMAGE_COST.set(Some(learned_image_token_cost(
        home,
        &route.model,
        &route.base_url,
    )));
}

pub fn count_images(messages: &[Value]) -> usize {
    fn count(v: &Value, types: &[&str]) -> usize {
        v.as_array()
            .into_iter()
            .flatten()
            .filter(|part| {
                part["type"]
                    .as_str()
                    .is_some_and(|kind| types.contains(&kind))
            })
            .count()
    }
    let image_types = &["image", "image_url", "input_image"];
    messages
        .iter()
        .map(|message| {
            let content = &message["content"];
            let nested = if content["_multimodal"] == true {
                count(&content["content"], &["image", "image_url"])
            } else {
                0
            };
            count(content, image_types)
                + count(&message["output"], image_types)
                + count(&message["_anthropic_content_blocks"], &["image"])
                + nested
        })
        .sum()
}

pub fn calibrate_from_usage_with(
    home: &Path,
    state: &AccountingState,
    messages: &[Value],
    prompt_tokens: usize,
    estimate: impl FnOnce(&[Value]) -> usize,
) -> Option<usize> {
    if prompt_tokens == 0 {
        return None;
    }
    let anchor = state.usage_anchor.as_deref()?;
    let n = count_images(unpriced_delta(messages, anchor));
    if n == 0 {
        return None;
    }
    let (text_only, _) = image_cost_context(Some(0), || {
        anchored_reading_with(messages, anchor, estimate)
    })?;
    let unit = prompt_tokens.checked_sub(text_only)? / n;
    if !(64..=32_768).contains(&unit) {
        return None;
    }
    let path = cache_path(home);
    let mut tables = learned().lock().unwrap();
    let prices = tables
        .entry(path.clone())
        .or_insert_with(|| read_prices(&path));
    let key = route_key(&state.route.model, &state.route.base_url);
    let cost = prices.get(&key).map_or(unit, |&prior| (unit + prior) / 2);
    prices.insert(key, cost);
    IMAGE_COST.set(Some(cost));
    let _ = write_prices(&path, prices);
    Some(cost)
}

pub fn calibrate_from_usage(
    home: &Path,
    state: &AccountingState,
    messages: &[Value],
    prompt_tokens: usize,
) -> Option<usize> {
    calibrate_from_usage_with(home, state, messages, prompt_tokens, estimate)
}

pub fn lookup_vocabulary_keys(key: &str) -> Option<&'static str> {
    match key {
        "USAGE_ANCHOR_MODEL_CONFIG_KEY" => Some("_usage_anchor"),
        "CONTEXT_ROUTE_MODEL_CONFIG_KEY" => Some("_context_route"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Msg {
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        context_length,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
    }
}

crate::native::inputs::required! {
    Anchor {
        base_count,
        prompt_tokens,
    }
    Route {
        model,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Anchor {
        base_last_fp,
        base_last_role,
        base_prefix_fp,
        completion_tokens || 0,
        prompt_only,
    }
    BaseMsg {
        role,
    }
}

crate::native::inputs::assign! {
    Route {
        set_context_length ["context_length"],
    }
}

crate::native::inputs::checks! {
    Anchor {
        has_prompt_only ["prompt_only"] truthy,
    }
}
