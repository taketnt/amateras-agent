//! Content-keyed token memo. Retired owners cannot republish in-flight estimates.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
pub const MSG_TOKENS_CACHE_MAX: usize = 4096;
pub const MSG_TOKENS_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const ACTIVE_WINDOW: Duration = Duration::from_secs(60);
pub type MessageKey = [u8; 32];

#[derive(Default, Clone)]
pub struct MemoOwner(Arc<AtomicBool>);
impl MemoOwner {
    pub fn retired(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
#[derive(Default)]
pub struct MemoPins {
    bytes: usize,
    strings: HashSet<MessageKey>,
}
fn pin(text: &str, pins: &mut MemoPins) {
    pins.bytes = pins
        .bytes
        .saturating_add(text.len())
        .saturating_add(120 + std::mem::size_of::<String>());
    if text.chars().take(65).count() > 64 {
        pins.strings.insert(Sha256::digest(text.as_bytes()).into());
    }
}
fn collect(value: &Value, keys: bool, pins: &mut MemoPins) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if keys {
                    pin(k, pins)
                }
                collect(v, keys, pins)
            }
        }
        Value::Array(items) => {
            for v in items {
                collect(v, keys, pins)
            }
        }
        Value::String(s) => pin(s, pins),
        _ => {}
    }
}
pub fn message_fingerprint(value: &Value) -> (MessageKey, MemoPins) {
    let mut pins = MemoPins::default();
    collect(value, true, &mut pins);
    (Sha256::digest(value.to_string().as_bytes()).into(), pins)
}
struct Entry {
    owner: Option<MemoOwner>,
    pins: MemoPins,
    touched: Instant,
    text: usize,
    images: usize,
}
#[derive(Default)]
struct Entries {
    map: HashMap<MessageKey, Entry>,
    order: VecDeque<MessageKey>,
    bytes: usize,
}
impl Entries {
    fn remove(&mut self, key: &MessageKey) {
        if let Some(e) = self.map.remove(key) {
            self.bytes = self.bytes.saturating_sub(e.pins.bytes);
        }
    }
}
#[derive(Default)]
pub struct TokenMemo(Mutex<Entries>);
impl TokenMemo {
    pub fn lookup_message_tokens(&self, key: &MessageKey) -> Option<(usize, usize)> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = state.map.get_mut(key)?;
        entry.touched = Instant::now();
        let result = (entry.text, entry.images);
        state.order.retain(|k| k != key);
        state.order.push_back(*key);
        Some(result)
    }
    pub fn remember_message_tokens(
        &self,
        key: MessageKey,
        pins: MemoPins,
        text: usize,
        images: usize,
        owner: Option<&MemoOwner>,
    ) {
        if pins.bytes > MSG_TOKENS_CACHE_MAX_BYTES {
            return;
        }
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if owner.is_some_and(MemoOwner::retired) {
            return;
        }
        s.remove(&key);
        s.order.retain(|k| k != &key);
        s.order.push_back(key);
        s.bytes += pins.bytes;
        s.map.insert(
            key,
            Entry {
                owner: owner.cloned(),
                pins,
                touched: Instant::now(),
                text,
                images,
            },
        );
        while s.order.len() > 1
            && (s.order.len() > MSG_TOKENS_CACHE_MAX || s.bytes > MSG_TOKENS_CACHE_MAX_BYTES)
        {
            let oldest = s.order[0];
            if s.map[&oldest].touched.elapsed() <= ACTIVE_WINDOW {
                break;
            }
            s.order.pop_front();
            s.remove(&oldest);
        }
    }
    pub fn retained_bytes(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).bytes
    }
    pub fn forget_message_token_memo(
        &self,
        messages: &Value,
        keep: Option<&Value>,
        owner: Option<&MemoOwner>,
        retire: bool,
    ) -> usize {
        let mut pins = MemoPins::default();
        collect(messages, false, &mut pins);
        if let Some(keep) = keep {
            let mut retained = MemoPins::default();
            collect(keep, false, &mut retained);
            pins.strings.retain(|s| !retained.strings.contains(s));
        }
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = owner.filter(|_| retire) {
            o.0.store(true, Ordering::Release);
        }
        let stale: HashSet<_> = s
            .map
            .iter()
            .filter_map(|(key, entry)| {
                let same = owner
                    .zip(entry.owner.as_ref())
                    .is_some_and(|(a, b)| a.matches(b));
                let belongs = retire && same;
                let shared = (entry.owner.is_none() || same)
                    && !pins.strings.is_disjoint(&entry.pins.strings);
                (belongs || shared).then_some(*key)
            })
            .collect();
        for k in &stale {
            s.remove(k);
        }
        s.order.retain(|k| !stale.contains(k));
        stale.len()
    }
}

pub const LEAF_OVERHEAD_BYTES: usize = 120;
pub const ACTIVE_WINDOW_S: f64 = 60.0;
