use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
/// Retire the exact sessions selected by the host. The last holder flag
/// accounts for shared launchers across profiles and local sidecars.
pub fn cleanup_profile_browsers(
    sessions: &mut super::session::Sessions,
    home: &str,
    selected: &[(String, u64)],
    mut retire: impl FnMut(super::session::Session, bool),
) -> usize {
    let mut count = 0;
    for (key, generation) in selected {
        if let Some((session, last)) = sessions.release(home, key, *generation) {
            retire(session, last);
            count += 1;
        }
    }
    count
}
pub fn session_expiry_timestamp(info: &Value) -> Option<f64> {
    let v = &info["expires_at"];
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    let raw = v.as_str()?.trim();
    let raw = raw
        .strip_suffix('z')
        .map_or_else(|| raw.to_owned(), |v| format!("{v}Z"));
    let raw = if raw.len() == 10 || raw.len() == 8 {
        format!("{raw}T00:00:00")
    } else {
        raw
    };
    crate::cron::jobs_time::oneshot_instant(&raw, Some("UTC"))
}
pub fn session_has_expired(info: &Value, now: f64) -> bool {
    session_expiry_timestamp(info).is_some_and(|deadline| now >= deadline)
}
#[derive(Default)]
pub struct TabActivity {
    pub timestamps: BTreeMap<String, f64>,
    pub created: BTreeSet<String>,
    pub protected: BTreeSet<String>,
}
impl TabActivity {
    pub fn record_session_created_targets(&mut self, ids: &[String], now: f64) {
        if !now.is_finite() {
            return;
        }
        for id in ids.iter().filter(|s| !s.is_empty()) {
            self.created.insert(id.clone());
            self.timestamps.insert(id.clone(), now);
        }
    }
    pub fn forget(&mut self, id: &str) {
        self.timestamps.remove(id);
        self.created.remove(id);
        self.protected.remove(id);
    }
    /// Plan only. Protect human-owned tabs and always leave at least one page.
    pub fn select_tabs_to_close(
        &self,
        pages: &[String],
        close: &BTreeSet<String>,
        now: f64,
        max_tabs: usize,
        idle_timeout: f64,
    ) -> Vec<String> {
        if !now.is_finite() {
            return vec![];
        }
        let mut seen = BTreeSet::new();
        let mut remaining: Vec<_> = pages
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .cloned()
            .collect();
        let mut out = Vec::new();
        let age = |id: &str| {
            self.timestamps
                .get(id)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(now)
        };
        for pass in 0..3 {
            if pass == 2 {
                if max_tabs == 0 {
                    break;
                }
                remaining.sort_by(|a, b| age(a).total_cmp(&age(b)));
            }
            let mut count = remaining.len();
            remaining.retain(|id| {
                if count <= 1 || self.protected.contains(id) || !self.created.contains(id) {
                    return true;
                }
                let remove = match pass {
                    0 => close.contains(id),
                    1 => idle_timeout > 0.0 && now - age(id) >= idle_timeout,
                    _ => count > max_tabs,
                };
                if remove {
                    count -= 1;
                    out.push(id.clone());
                }
                !remove
            });
        }
        out
    }
}

crate::native::inputs::fields! {
    Msg {
        id,
        result || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        owner_task_id,
    }
}

pub const MAX_SHARED_BROWSER_TABS: usize = 20;
pub const SHARED_TAB_IDLE_TIMEOUT_S: f64 = 1800.0;
pub const TAB_CDP_TIMEOUT_S: f64 = 3.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Features {
        lightpanda,
        real_profile,
        sandbox,
    }
    SessionInfo {
        cdp_url || "",
        expires_at,
        features || {},
        owner_task_id,
        session_name => "",
        target_ids,
    }
}

crate::native::inputs::required! {
    Active {
        launcher_key,
    }
    Msg {
        error,
    }
    SessionInfo {
        launcher_key,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Active {
        cdp_url,
        launcher_key,
    }
    SessionInfo {
        bb_session_id,
        home_key,
    }
}

crate::native::inputs::checks! {
    Active {
        has_launcher_key ["launcher_key"] truthy,
    }
    Features {
        has_lightpanda ["lightpanda"] truthy,
        has_sandbox ["sandbox"] truthy,
    }
    SessionInfo {
        has_launcher_key ["launcher_key"] truthy,
    }
}
