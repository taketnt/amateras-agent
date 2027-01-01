use serde_json::Value;
use std::collections::HashSet;

pub fn resolve_max_concurrent_sessions(config: &Value) -> Option<usize> {
    let v = config
        .get("max_concurrent_sessions")
        .unwrap_or(&config["gateway"]["max_concurrent_sessions"]);
    let n = match v {
        Value::String(s) => s.trim().parse().ok()?,
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64()?;
            if x.fract() != 0.0 || x >= usize::MAX as f64 {
                return None;
            }
            x as usize
        }
        _ => usize::try_from(v.as_u64()?).ok()?,
    };
    (n > 0).then_some(n)
}

pub fn format_age(seconds: f64) -> String {
    let minutes = (seconds / 60.0) as u64;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m}m"),
    }
}

pub fn is_authority_lease(entry: &Value) -> bool {
    entry["track_liveness"] == true && entry["metadata"]["authority"] == 1
}

fn pid(entry: &Value) -> Option<u32> {
    let v = &entry["pid"];
    let n = match v.as_str() {
        Some(s) => s.trim().parse().ok()?,
        None => u32::try_from(v.as_u64()?).ok()?,
    };
    (n > 0).then_some(n)
}

fn valid(entry: &Value) -> bool {
    let start = &entry["process_start_time"];
    ["lease_id", "session_id"]
        .iter()
        .all(|&k| entry[k].as_str().is_some_and(|s| !s.trim().is_empty()))
        && pid(entry).is_some()
        && (entry["surface"].is_null() || entry["surface"].is_string())
        && (entry["track_liveness"].is_null() || entry["track_liveness"].is_boolean())
        && (entry["metadata"].is_null() || entry["metadata"].is_object())
        && (start.is_null()
            || start == ""
            || start.as_f64().is_some()
            || start
                .as_str()
                .is_some_and(|s| s.trim().parse::<f64>().is_ok_and(f64::is_finite)))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    InvalidRegistry,
    Owned,
    Limit,
}

pub fn read_entries(text: &str, strict: bool) -> Result<Vec<Value>, Refusal> {
    let parsed = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok();
    let Some(rows) = parsed
        .as_ref()
        .and_then(|v| v.get("entries").unwrap_or(v).as_array())
    else {
        return if strict {
            Err(Refusal::InvalidRegistry)
        } else {
            Ok(vec![])
        };
    };
    let mut seen = HashSet::new();
    if strict
        && rows
            .iter()
            .any(|e| !valid(e) || !seen.insert(e["lease_id"].as_str().unwrap()))
    {
        return Err(Refusal::InvalidRegistry);
    }
    Ok(rows.iter().filter(|e| e.is_object()).cloned().collect())
}

/// Run under the registry lock on strictly decoded, live entries. The caller
/// supplies a fresh lease for this process and commits the updated snapshot.
pub fn admit(entries: &mut Vec<Value>, entry: Value, config: &Value) -> Result<(), Refusal> {
    if !valid(&entry)
        || pid(&entry) != Some(std::process::id())
        || entries.iter().any(|v| v["lease_id"] == entry["lease_id"])
    {
        return Err(Refusal::InvalidRegistry);
    }
    let live = &entry["metadata"]["live_session_id"];
    let mut replace = None;
    for (i, old) in entries.iter().enumerate() {
        if old["session_id"] == entry["session_id"] {
            if replace.is_some()
                || pid(old) != pid(&entry)
                || live.as_str().is_none_or(|s| s.is_empty())
                || old["metadata"]["live_session_id"] != *live
            {
                return Err(Refusal::Owned);
            }
            replace = Some(i);
        }
    }
    if let Some(i) = replace {
        entries[i] = entry;
    } else if resolve_max_concurrent_sessions(config).is_some_and(|n| entries.len() >= n) {
        return Err(Refusal::Limit);
    } else {
        entries.push(entry);
    }
    Ok(())
}

crate::hermes_cli::config::readers! {
    Config {
        max_concurrent_sessions,
        gateway,
    }
    GatewayCfg {
        max_concurrent_sessions,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ActiveSessionLease {
        lease_id: String,
        session_id: String,
        surface: String,
        enabled: bool => true,
        released: bool => false,
        state_path: Option<std::path::PathBuf> => null,
        lock_path: Option<std::path::PathBuf> => null,
        track_liveness: bool => false,
    }
}

crate::native::failure::named! {
    ActiveSessionRegistryError: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        entries,
    }
    Entry {
        pid,
        process_start_time,
        started_at,
        track_liveness,
    }
}

pub const SELF_ORPHAN_GRACE_SECONDS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        pid,
        surface,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        max_concurrent_sessions ["max_concurrent_sessions"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        gateway,
        max_concurrent_sessions,
    }
    Existing {
        session_id || "",
    }
    GatewayCfg {
        max_concurrent_sessions,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_metadata ["metadata"],
        set_track_liveness ["track_liveness"] => true,
    }
    Facts {
        set_age_minutes ["age_minutes"],
    }
    Own {
        set_metadata ["metadata"],
        set_session_id ["session_id"],
        set_updated_at ["updated_at"],
    }
}

crate::native::inputs::checks! {
    Entry {
        track_liveness_is_true ["track_liveness"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn owner_precedes_limit_and_can_refresh() {
        let mut entries = vec![];
        let config = json!({"gateway":{"max_concurrent_sessions":"1"}});
        let make = |id: &str, session: &str, live: &str| {
            json!({"lease_id":id,"session_id":session,
            "pid":std::process::id(),"metadata":{"live_session_id":live}})
        };
        admit(&mut entries, make("1", "a", "x"), &config).unwrap();
        assert_eq!(
            admit(&mut entries, make("2", "a", "y"), &config),
            Err(Refusal::Owned)
        );
        assert_eq!(
            admit(&mut entries, make("2", "b", "y"), &config),
            Err(Refusal::Limit)
        );
        admit(&mut entries, make("2", "a", "x"), &config).unwrap();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn strict_registry_and_disabled_limit() {
        assert!(read_entries(r#"{"entries":[{}]}"#, true).is_err());
        assert_eq!(
            resolve_max_concurrent_sessions(&json!({"max_concurrent_sessions":null,
            "gateway":{"max_concurrent_sessions":1}})),
            None
        );
        assert_eq!(format_age(3660.0), "1h1m");
    }
}
