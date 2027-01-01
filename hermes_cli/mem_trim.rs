//! Caller-driven memory accounting. No implicit /proc access or allocator calls.
use serde_json::{json, Value};

pub const IDLE_COLLECT_AFTER_SECONDS: f64 = 300.0;
pub const FORCE_FLOOR_SECONDS: f64 = 5.0;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub enabled: bool,
    pub cooldown: f64,
    pub log_every_n: u64,
    pub min_delta_mb: f64,
}

pub fn config_settings(config: &Value) -> Settings {
    let c = &config["context"]["memory_trim"];
    let number = |key: &str, d: f64| {
        c[key]
            .as_f64()
            .or_else(|| c[key].as_str()?.trim().parse().ok())
            .filter(|x| x.is_finite())
            .unwrap_or(d)
            .max(0.)
    };
    Settings {
        enabled: c["enabled"].as_bool().unwrap_or(true),
        cooldown: number("cooldown_seconds", 60.),
        log_every_n: number("log_every_n", 1.).max(1.) as u64,
        min_delta_mb: number("info_log_min_delta_mb", 0.),
    }
}

pub fn collect_memory_snapshot(
    status: Option<&str>,
    threads: usize,
    history_bytes: Option<u64>,
) -> Value {
    let mut snapshot = json!({"rss_kib":null,"rss_anon_kib":null,"thread_count":threads});
    for line in status.unwrap_or_default().lines() {
        let Some((key, v)) = line.split_once(':') else {
            continue;
        };
        let name = match key {
            "VmRSS" => "rss_kib",
            "RssAnon" => "rss_anon_kib",
            _ => continue,
        };
        if let Some(n) = v
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok())
        {
            snapshot[name] = json!(n);
        }
    }
    if let Some(n) = history_bytes {
        snapshot["history_bytes"] = json!(n);
    }
    snapshot
}

pub fn should_log_trim(
    s: Settings,
    force: bool,
    count: u64,
    before: &Value,
    after: &Value,
) -> bool {
    if force {
        return true;
    }
    if count % s.log_every_n.max(1) != 0 {
        return false;
    }
    before["rss_kib"]
        .as_u64()
        .zip(after["rss_kib"].as_u64())
        .is_none_or(|(a, b)| a.abs_diff(b) as f64 >= s.min_delta_mb * 1024.)
}

pub trait TrimHost {
    fn collect(&mut self);
    fn release(&mut self) -> bool;
    fn snapshot(&self) -> Value;
    fn report(&mut self, before: &Value, after: &Value);
}

#[derive(Default)]
pub struct Trimmer {
    last_full: Option<f64>,
    last_alloc: Option<f64>,
    idle_since: Option<f64>,
    closed: bool,
    calls: u64,
}

impl Trimmer {
    pub fn note_agent_closed(&mut self) {
        self.closed = true;
    }

    pub fn trim_memory(
        &mut self,
        host: &mut impl TrimHost,
        s: Settings,
        now: f64,
        force: bool,
        collect: bool,
    ) -> bool {
        if !s.enabled || !now.is_finite() {
            return false;
        }
        let last = if collect {
            self.last_full
        } else {
            self.last_alloc
        };
        let cooldown = if force {
            FORCE_FLOOR_SECONDS
        } else {
            s.cooldown
        };
        if last.is_some_and(|t| now - t < cooldown) {
            return false;
        }
        self.last_alloc = Some(now);
        let before = host.snapshot();
        if collect {
            self.last_full = Some(now);
            host.collect();
        }
        let released = host.release();
        let after = host.snapshot();
        self.calls = self.calls.saturating_add(1);
        if released && should_log_trim(s, force, self.calls, &before, &after) {
            host.report(&before, &after);
        }
        released
    }

    pub fn trim_memory_when_idle(
        &mut self,
        host: &mut impl TrimHost,
        s: Settings,
        now: f64,
        since: Option<f64>,
    ) -> bool {
        if !s.enabled || !now.is_finite() {
            return false;
        }
        let due = since.is_some_and(|t| {
            t.is_finite()
                && now - t >= IDLE_COLLECT_AFTER_SECONDS
                && (self.idle_since != since || self.closed)
        });
        if due {
            self.idle_since = since;
            self.closed = false;
            host.collect();
        }
        self.trim_memory(host, s, now, due, false)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        context,
    }
    Settings {
        enabled,
        cooldown_seconds,
        log_every_n,
        info_log_min_delta_mb,
    }
}

pub const DEFAULT_COOLDOWN_SECONDS: f64 = 60.0;
pub const DEFAULT_LOG_EVERY_N: usize = 1;
pub const DEFAULT_INFO_LOG_MIN_DELTA_MB: f64 = 0.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        memory_trim,
    }
}

crate::native::inputs::required! {
    Settings {
        enabled,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    After {
        rss_anon_kib,
        rss_kib,
        thread_count,
    }
    Before {
        rss_anon_kib,
        rss_kib,
    }
    Config {
        context,
    }
    Settings {
        cooldown_seconds,
        enabled,
        info_log_min_delta_mb,
        log_every_n,
    }
}

crate::native::inputs::assign! {
    Snapshot {
        set_history_bytes ["history_bytes"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_and_delta_threshold() {
        let before = collect_memory_snapshot(Some("VmRSS: 1025 kB\nRssAnon: 200 kB"), 3, Some(12));
        let after = json!({"rss_kib":1});
        let s = config_settings(
            &json!({"context":{"memory_trim":{"log_every_n":2,"info_log_min_delta_mb":1}}}),
        );
        assert_eq!(before["rss_anon_kib"], 200);
        assert!(!should_log_trim(s, false, 1, &before, &after));
        assert!(should_log_trim(s, false, 2, &before, &after));
        assert!(should_log_trim(s, true, 3, &after, &after));
    }
}
