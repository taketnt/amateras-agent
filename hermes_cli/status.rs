//! Short and full offline status. Deep mode displays existing readiness observations.
use super::runtime_readiness::Readiness;
use super::status_auth::{label, AuthFacts};
use super::status_report::status_sections;
use crate::gateway::platform_registry::core_ships_platform;
use crate::providers::Registry;
use rusqlite::Connection;
use serde_json::Value;
use std::{fs, path::Path};

pub fn configured_model_label(config: &Value) -> &str {
    let model = &config["model"];
    [
        model["default"].as_str(),
        model["name"].as_str(),
        model.as_str(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty())
    .unwrap_or("(not set)")
}

fn visible(s: &str) -> String {
    crate::utils::text::strip_ansi(s)
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect()
}

fn read_local(path: &Path) -> Result<Option<Value>, ()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() <= 16 << 20 => {}
        _ => return Err(()),
    }
    let text = fs::read_to_string(path).map_err(|_| ())?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map(Some)
        .map_err(|_| ())
}

pub fn cron_summary(home: &Path) -> String {
    let error = "(error reading jobs file)";
    match read_local(&home.join("cron/jobs.json")) {
        Ok(None) => "0".into(),
        Ok(Some(root)) => {
            let jobs = match root.get("jobs") {
                None if root.is_object() => return "0 active, 0 total".into(),
                Some(Value::Array(rows)) if rows.iter().all(Value::is_object) => rows,
                _ => return error.into(),
            };
            let active = jobs
                .iter()
                .filter(|j| j["enabled"].as_bool().unwrap_or(true))
                .count();
            format!("{active} active, {} total", jobs.len())
        }
        Err(_) => error.into(),
    }
}

pub fn active_sessions(home: &Path, db: Option<&Connection>) -> Option<(usize, Option<f64>)> {
    if let Some(conn) = db {
        let row = conn.query_row(
            "SELECT count(*),max(last_active) FROM sessions WHERE ended_at IS NULL AND source='gateway'",
            [],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<f64>>(1)?)));
        if let Ok((count, stamp)) = row {
            if count > 0 {
                return Some((count as usize, stamp));
            }
        }
    }
    match read_local(&home.join("sessions/sessions.json")) {
        Ok(Some(Value::Object(rows))) => {
            Some((rows.keys().filter(|k| !k.starts_with('_')).count(), None))
        }
        Ok(None) => Some((0, None)),
        _ => None,
    }
}

#[derive(Default)]
pub struct StatusFacts {
    pub emergency_stop: bool,
    pub running: Option<bool>,
    pub multiplexed: bool,
    pub platforms: Vec<String>,
    pub provider: String,
    pub terminal_backend: String,
    pub sudo_enabled: bool,
    pub slot_usage: Option<(usize, usize)>,
    pub egress_summary: Option<String>,
    pub auth: AuthFacts,
}

pub fn show_status(
    home: &Path,
    config: &Value,
    registry: &Registry,
    facts: &StatusFacts,
    db: Option<&Connection>,
    full: bool,
    deep: Option<&Readiness<'_>>,
) -> Vec<String> {
    let full = full || deep.is_some();
    let mut lines = vec!["Amateras Agent Status".into()];
    if facts.emergency_stop {
        lines.push("PAUSED (global emergency stop)".into());
    }
    if full {
        lines.push("Environment".into());
        lines.push(format!("  Profile: {}", visible(&home.to_string_lossy())));
        let env_file = home
            .join(".env")
            .symlink_metadata()
            .is_ok_and(|st| st.is_file());
        lines.push(format!(
            "  .env file: {}",
            if env_file { "exists" } else { "not found" }
        ));
    }
    let model = configured_model_label(config);
    let provider = if facts.provider.is_empty() {
        config["model"]["provider"].as_str().unwrap_or("auto")
    } else {
        facts.provider.as_str()
    };
    let effective = if provider == "openrouter"
        && config["model"]["base_url"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && !s.starts_with("https://openrouter.ai/"))
    {
        "custom"
    } else {
        provider
    };
    lines.push(format!("  Model: {}", visible(model)));
    lines.push(format!("  Provider: {}", label(effective)));
    if full {
        lines.extend(facts.auth.render_api_keys(registry));
        lines.extend(facts.auth.render_auth_providers());
        lines.push("Terminal Backend".into());
        let backend = if facts.terminal_backend.is_empty() {
            config["terminal"]["backend"].as_str().unwrap_or("local")
        } else {
            &facts.terminal_backend
        };
        lines.push(format!("  Backend: {}", visible(backend)));
        lines.push(format!(
            "  Sudo: {}",
            if facts.sudo_enabled {
                "enabled"
            } else {
                "disabled"
            }
        ));
    } else {
        let names = facts.auth.authenticated_provider_names();
        lines.push(format!(
            "  Providers: {}",
            if names.is_empty() {
                "none connected".into()
            } else {
                names.join(", ")
            }
        ));
    }
    let gateway = match facts.running {
        Some(true) => "running",
        _ if facts.multiplexed => "running (via the default-profile multiplexer)",
        Some(false) => "stopped",
        None => "unknown",
    };
    let mut platforms: Vec<_> = facts
        .platforms
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s != "api_server" && core_ships_platform(s))
        .collect();
    platforms.sort();
    platforms.dedup();
    lines.push(format!("  Gateway: {gateway}"));
    lines.push(format!(
        "  Platforms: {}",
        if platforms.is_empty() {
            "none configured".into()
        } else {
            platforms.join(", ")
        }
    ));
    lines.push(format!("  Jobs: {}", cron_summary(home)));
    if !full {
        lines.push("Run 'amateras status --full' for every section".into());
        return lines;
    }
    lines.push("Sessions".into());
    match active_sessions(home, db) {
        Some((count, last)) => {
            lines.push(format!("  Active: {count}"));
            if let Some(t) = last.filter(|t| *t > 0.0) {
                lines.push(format!(
                    "  Last activity: {}",
                    crate::cron::jobs_time::utc_iso(t)
                ));
            }
        }
        None => lines.push("  Active: unknown".into()),
    }
    if let Some((used, cap)) = facts.slot_usage {
        lines.push(format!("  Slots: {used}/{cap}"));
    }
    if let Some(check) = deep {
        let state = check.check_runtime_readiness(None);
        let verdict = if state["ok"] == true {
            "ready"
        } else {
            "unavailable"
        };
        lines.push(format!("Local runtime check: {verdict}"));
    }
    lines.extend(
        status_sections(facts.egress_summary.as_deref())
            .iter()
            .map(|s| visible(s)),
    );
    lines
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("OPENROUTER_API_KEY", InputType::Text, None),
        Input::new("SUDO_PASSWORD", InputType::Text, None),
        Input::new("TERMINAL_CONTAINER_PERSISTENT", InputType::Text, None),
        Input::new("TERMINAL_ENV", InputType::Text, None),
        Input::new("TERMINAL_VERCEL_IMAGE", InputType::Text, None),
        Input::new("TERMINAL_VERCEL_RUNTIME", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
    ModelCfg {
        default,
        name,
        base_url,
    }
    TerminalCfg {
        backend => "local",
        container_persistent => true,
        vercel_runtime,
        vercel_image,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        session_id,
        started_at,
        surface || "unknown",
    }
    State {
        reason,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        base_url || "",
        name || "",
    }
}

crate::native::inputs::required! {
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_name ["default", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model,
    }
    ModelCfg {
        default_field ["default"],
    }
    TerminalCfg {
        backend => "local",
        container_persistent => true,
        vercel_image,
        vercel_runtime,
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        base_url_strip ["base_url"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn active_rows_and_platform_filter() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE sessions(last_active REAL, ended_at REAL, source TEXT);
            INSERT INTO sessions VALUES(5,NULL,'gateway'),(9,10,'gateway'),(20,NULL,'cli');",
        )
        .unwrap();
        let home = Path::new("nonexistent-status-fixture");
        assert_eq!(active_sessions(home, Some(&db)), Some((1, Some(5.0))));
        let facts = StatusFacts {
            platforms: vec!["slack".into(), "api_server".into(), "other".into()],
            multiplexed: true,
            ..StatusFacts::default()
        };
        let lines = show_status(
            home,
            &json!({"model":{"name":"m"}}),
            &Registry::new(),
            &facts,
            Some(&db),
            false,
            None,
        );
        assert!(lines.iter().any(|s| s == "  Platforms: slack"));
        assert!(lines.iter().any(|s| s.contains("multiplexer")));
    }
}
