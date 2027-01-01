//! Cross-session cache observations. Storage is supplied by the caller.
use super::prompt_cache_lifecycle::warmer::cache_warming_delay_s;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
pub const MAX_ENTRIES: usize = 500;
pub const EXPIRY_SECONDS: f64 = 604800.0;
pub const MIN_SAMPLES: usize = 2;
pub const MIN_LEARNED_FIRE_SECONDS: f64 = 60.0;

pub fn normalize_base_url(raw: &str) -> String {
    let raw = raw.split('#').next().unwrap_or("");
    let Some((scheme, rest)) = raw.split_once("://") else {
        return raw
            .split('?')
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .into();
    };
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let mut host = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let default = match scheme.as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => "",
    };
    if !default.is_empty() && host.ends_with(default) {
        host.truncate(host.len() - default.len());
    }
    let path = path.split('?').next().unwrap_or("");
    format!(
        "{scheme}://{host}{}",
        path.strip_suffix('/').unwrap_or(path)
    )
}
pub fn route_key(provider: &str, url: &str, model: &str, explicit: bool) -> String {
    [
        provider,
        &normalize_base_url(url),
        model,
        if explicit { "explicit" } else { "implicit" },
    ]
    .join("|")
}
fn list<'a>(e: &'a Value, k: &str) -> &'a [Value] {
    e[k].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn count(e: &Value, k: &str) -> u64 {
    e[k].as_u64().unwrap_or(0)
}
fn valid(e: &Value, now: f64) -> bool {
    e["updated"]
        .as_f64()
        .is_some_and(|t| now >= t && now - t < EXPIRY_SECONDS)
        && ["reads", "attempts", "write_on_hit", "samples"]
            .iter()
            .all(|k| e.get(*k).is_none_or(Value::is_u64))
        && e.get("longest_hit").is_none_or(Value::is_number)
        && [
            "hit_gaps",
            "miss_gaps",
            "write_on_hit_gaps",
            "miss_gaps_sessions",
            "write_on_hit_gaps_sessions",
        ]
        .iter()
        .all(|k| {
            e.get(*k).is_none_or(|x| {
                x.as_array().is_some_and(|a| {
                    a.len() <= 8
                        && a.iter().all(|v| {
                            if k.ends_with("sessions") {
                                v.is_string()
                            } else {
                                v.as_f64().is_some_and(|x| x >= 0.0)
                            }
                        })
                })
            })
        })
}
fn ids(e: &Value, k: &str) -> Vec<Value> {
    let mut s = list(e, &format!("{k}_sessions")).to_vec();
    let n = list(e, k).len();
    s.reverse();
    s.resize(n, json!(""));
    s.reverse();
    s
}
fn sessions(e: &Value, k: &str) -> usize {
    ids(e, k)
        .into_iter()
        .map(|id| id.to_string())
        .collect::<HashSet<_>>()
        .len()
}
fn push(e: &mut Value, k: &str, gap: f64, sid: &str) {
    let mut a = list(e, k).to_vec();
    a.push(json!((gap * 10.0).round_ties_even() / 10.0));
    if k == "hit_gaps" {
        if a.len() > 8 {
            a.remove(0);
        }
    } else {
        let mut s = ids(e, k);
        s.push(json!(sid));
        if a.len() > 8 {
            let i = s
                .iter()
                .position(|x| s.iter().filter(|y| *y == x).count() > 1)
                .unwrap_or(0);
            s.remove(i);
            a.remove(i);
        }
        e[format!("{k}_sessions")] = Value::Array(s);
    }
    e[k] = Value::Array(a);
}
fn max_hit(e: &Value) -> f64 {
    list(e, "hit_gaps")
        .iter()
        .filter_map(Value::as_f64)
        .fold(0.0, f64::max)
}
pub fn learned_lifetime(e: &Value, tier: f64) -> Option<f64> {
    let longest = max_hit(e).max(e["longest_hit"].as_f64().unwrap_or_default());
    let mut seen = HashSet::new();
    let early = list(e, "miss_gaps")
        .iter()
        .zip(ids(e, "miss_gaps"))
        .filter_map(|(v, id)| {
            let gap = v.as_f64()?;
            if gap > longest && gap < tier {
                seen.insert(id.to_string());
                Some(gap)
            } else {
                None
            }
        })
        .reduce(f64::min);
    if seen.len() >= MIN_SAMPLES {
        early
    } else {
        None
    }
}
fn rule(e: &Value, tier: Option<f64>) -> Option<String> {
    if count(e, "reads") == 0
        && count(e, "attempts") >= 2
        && sessions(e, "miss_gaps") >= MIN_SAMPLES
    {
        return Some("no-cache".into());
    }
    if count(e, "write_on_hit") >= 2 && sessions(e, "write_on_hit_gaps") >= MIN_SAMPLES {
        return Some("write-on-hit".into());
    }
    let life = learned_lifetime(e, tier?)?;
    Some(
        if cache_warming_delay_s(life).is_none_or(|d| d < MIN_LEARNED_FIRE_SECONDS) {
            "short-lived".into()
        } else {
            format!("lifetime:{}", life as u64)
        },
    )
}
pub fn display_rule(rule: &str) -> &str {
    if rule.starts_with("lifetime:") {
        "short-lived"
    } else {
        rule
    }
}
#[derive(Default)]
pub struct RouteStore(BTreeMap<String, Value>);
impl RouteStore {
    pub fn from_json(data: &Value, now: f64) -> Self {
        let mut db = Self::default();
        if let Some(obj) = data.as_object() {
            for (k, v) in obj {
                if valid(v, now) && !k.contains(['@', '?', '#']) {
                    db.0.insert(k.clone(), v.clone());
                }
            }
        }
        db.trim(now);
        db
    }
    fn trim(&mut self, now: f64) {
        self.0.retain(|_, v| valid(v, now));
        if self.0.len() > MAX_ENTRIES {
            let mut keys: Vec<_> = self
                .0
                .iter()
                .map(|(k, v)| (v["updated"].as_f64().unwrap_or_default(), k.clone()))
                .collect();
            keys.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, k) in keys.into_iter().take(self.0.len() - MAX_ENTRIES) {
                self.0.remove(&k);
            }
        }
    }
    pub fn snapshot(&self) -> Value {
        json!(self.0)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &mut self,
        key: &str,
        read: u64,
        write: u64,
        gap: Option<f64>,
        tier: Option<f64>,
        now: f64,
        replay: bool,
        sid: &str,
    ) -> bool {
        if !now.is_finite()
            || gap.is_some_and(|g| !g.is_finite() || g < 0.0)
            || (read == 0 && !gap.zip(tier).is_some_and(|(g, t)| g < t))
        {
            return false;
        }
        self.trim(now);
        let e = self.0.entry(key.into()).or_insert_with(|| json!({}));
        if read > 0 {
            if count(e, "reads") >= 2
                && (write as f64) < 0.5 * read as f64
                && gap.is_none_or(|g| g <= max_hit(e))
                && now - e["updated"].as_f64().unwrap_or(0.0) < 86400.0
            {
                return false;
            }
            e["reads"] = count(e, "reads").saturating_add(1).into();
            if let Some(g) = gap {
                push(e, "hit_gaps", g, sid);
                e["longest_hit"] = json!(max_hit(e).max(e["longest_hit"].as_f64().unwrap_or(0.0)));
            }
            if replay && (write.abs_diff(read) as f64) <= 0.05 * read as f64 {
                e["write_on_hit"] = count(e, "write_on_hit").saturating_add(1).into();
                push(e, "write_on_hit_gaps", gap.unwrap_or(0.0), sid);
            }
        } else {
            e["attempts"] = count(e, "attempts").saturating_add(1).into();
            push(e, "miss_gaps", gap.unwrap_or(0.0), sid);
        }
        e["samples"] = count(e, "samples").saturating_add(1).into();
        e["updated"] = json!(now);
        self.trim(now);
        true
    }
    fn entry(&self, key: &str, now: f64) -> &Value {
        self.0
            .get(key)
            .filter(|e| valid(e, now))
            .unwrap_or(&Value::Null)
    }
    pub fn rule_for(&self, key: &str, tier: Option<f64>, now: f64) -> Option<String> {
        rule(self.entry(key, now), tier)
    }
    pub fn warming_rule(
        &self,
        p: &str,
        u: &str,
        m: &str,
        marked: bool,
        tier: Option<f64>,
        now: f64,
    ) -> Option<String> {
        let e = self.entry(&route_key(p, u, m, marked), now);
        rule(e, tier).or_else(|| {
            if !marked && count(e, "reads") == 0 {
                self.rule_for(&route_key(p, u, m, true), None, now)
                    .filter(|r| r == "no-cache")
            } else {
                None
            }
        })
    }
    pub fn marker_preference(&self, p: &str, u: &str, m: &str, now: f64) -> Option<bool> {
        let e = self.entry(&route_key(p, u, m, true), now);
        if rule(e, None).as_deref() == Some("no-cache") {
            return Some(false);
        }
        (count(e, "reads") > 0
            && learned_lifetime(self.entry(&route_key(p, u, m, false), now), 1800.0).is_some())
        .then_some(true)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        attempts => 0,
        hit_gaps,
        longest_hit || 0.0,
        miss_gaps,
        samples => 0,
        write_on_hit => 0,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Explicit {
        reads,
    }
    Implicit {
        reads,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_attempts ["attempts"],
        set_longest_hit ["longest_hit"],
        set_reads ["reads"],
        set_samples ["samples"],
        set_updated ["updated"],
        set_write_on_hit ["write_on_hit"],
    }
}

crate::native::inputs::checks! {
    Explicit {
        has_reads ["reads"] truthy,
    }
}
