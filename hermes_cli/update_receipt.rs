//! One local update run. The owner holds the checkout lease across read and publish.
use super::update_cmd_common::Receipt;
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const TAIL_FOLLOWUPS: &[&str] = &[
    "dependencies",
    "launchers",
    "build",
    "maintenance",
    "profile_sync",
    "config_migration",
    "completion",
];
pub const BUILD_FOLLOWUPS: &[&str] = &["launchers", "build", "completion"];

pub fn is_update_receipt(row: &Value) -> bool {
    row.is_object()
        && (row["kind"].is_null() || row["kind"] == "update")
        && !["venv_rebuild", "feature_list", "refusal", "plugin_checks"]
            .iter()
            .any(|k| row.get(*k).is_some())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Clone, Debug)]
pub struct UpdateReceipt {
    data: Value,
}

impl UpdateReceipt {
    pub fn begin(id: &str, at: &str, previous: Value) -> io::Result<Self> {
        Self::resume(
            id,
            json!({
                "schema":1,"kind":"update","update_id":id,"started_at":at,
                "finished_at":null,"pid":std::process::id(),"outcome":"running",
                "pre_update":previous,"post_update":{},"steps":[],"skips":[],
                "gateway_restart":{},"fleet":[]
            }),
        )
    }

    pub fn resume(id: &str, mut data: Value) -> io::Result<Self> {
        if !valid_id(id)
            || !is_update_receipt(&data)
            || data["update_id"] != id
            || data["outcome"] != "running"
            || !data["finished_at"].is_null()
            || data["started_at"].as_str().is_none_or(|s| s.is_empty())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        for key in ["steps", "skips", "followups", "stages"] {
            if data.get(key).is_some_and(|v| !v.is_array()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        if let Some(map) = data.as_object_mut() {
            for key in ["writer_pid", "writer_create_time", "writer_boot_start"] {
                map.remove(key);
            }
        }
        Ok(Self { data })
    }

    pub fn data(&self) -> &Value {
        &self.data
    }

    fn append(&mut self, key: &str, item: Value) {
        if self.data.get(key).is_none() {
            self.data[key] = json!([]);
        }
        if let Some(rows) = self.data[key].as_array_mut() {
            rows.push(item);
        }
    }

    pub fn step(&mut self, name: &str, ok: bool, detail: &str, at: &str) {
        self.append(
            "steps",
            json!({"name":name,"ok":ok,"detail":detail,"at":at}),
        );
    }

    pub fn skip(&mut self, name: &str, reason: &str, at: &str) {
        self.append("skips", json!({"name":name,"reason":reason,"at":at}));
    }

    pub fn stage(&mut self, name: &str, outcome: &str, at: &str) {
        self.append("stages", json!({"name":name,"outcome":outcome,"at":at}));
    }

    pub fn followup(&mut self, step: &str, reason: &str, at: &str) {
        self.append("followups", json!({"step":step,"reason":reason,"at":at}));
    }

    pub fn owes(&self, names: &[&str]) -> bool {
        self.data["followups"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|r| r["step"].as_str().is_some_and(|step| names.contains(&step)))
        })
    }

    pub fn user_action(&mut self, step: &str, reason: &str) {
        let compact = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        let reason: String = compact.chars().take(500).collect();
        self.data["user_action"] = json!({"step":step,"reason":reason});
    }

    pub(super) fn fleet_result(&mut self, rows: &[Value], result: Value) {
        self.data["fleet"] = Value::Array(rows.to_vec());
        self.data["gateway_restart"] = result;
    }

    pub fn finalize(mut self, outcome: &str, at: &str, post: Value) -> io::Result<Value> {
        if at.trim().is_empty()
            || !matches!(
                outcome,
                "success" | "failed" | "partial" | "interrupted" | "refused"
            )
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let status = if outcome == "success" && !self.data["user_action"].is_null() {
            "partial"
        } else {
            outcome
        };
        self.data["outcome"] = json!(status);
        self.data["finished_at"] = json!(at);
        self.data["post_update"] = post;
        Ok(self.data)
    }
}

impl Receipt for UpdateReceipt {
    fn record_stop_reason(&mut self, reason: &str) {
        self.data["stop_class"] = json!(reason);
    }
    fn record_stop_without_receipt(&mut self, _: &str, _: &str) {
        // A pre-lock refusal must never update the current owner's record.
    }
}

pub fn run_file(root: &Path, data: &Value) -> io::Result<PathBuf> {
    let id = data["update_id"]
        .as_str()
        .filter(|s| valid_id(s))
        .ok_or(io::ErrorKind::InvalidData)?;
    let pid = data["pid"]
        .as_u64()
        .filter(|p| *p != 0)
        .ok_or(io::ErrorKind::InvalidData)?;
    let stamp: String = data["started_at"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .take(14)
        .collect();
    if !is_update_receipt(data) || stamp.len() != 14 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let (day, time) = stamp.split_at(8);
    Ok(root
        .join("logs/update_receipts")
        .join(format!("update_{day}_{time}_{pid}_{id}.json")))
}

/// The root is the authorized installation home, independent of the active profile.
pub fn persist(root: &Path, data: &Value) -> io::Result<PathBuf> {
    let path = run_file(root, data)?;
    let finished = data["finished_at"].as_str().is_some_and(|t| !t.is_empty());
    match data["outcome"].as_str() {
        Some("running") if data["finished_at"].is_null() => {}
        Some("success" | "partial" | "interrupted" | "failed" | "refused") if finished => {}
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    if path.is_symlink()
        || root.join("logs").is_symlink()
        || root.join("logs/update_receipts").is_symlink()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    match fs::read(&path) {
        Ok(bytes) => {
            let old: Value = serde_json::from_slice(&bytes)?;
            if old == *data {
                return Ok(path);
            }
            if !is_update_receipt(&old)
                || old["update_id"] != data["update_id"]
                || old["outcome"] != "running"
                || !old["finished_at"].is_null()
            {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    atomic_json_write_with(
        &path,
        data,
        &WriteOptions {
            mode: Some(0o600),
            create_mode: Some(0o600),
            fsync_dir: true,
            ..Default::default()
        },
        false,
        true,
    )?;
    Ok(path)
}

/// Resolve a single run, never a shared latest pointer.
pub fn read_run_record(root: &Path, id: &str) -> Option<(PathBuf, Value)> {
    let dir = root.join("logs/update_receipts");
    if !valid_id(id) || root.join("logs").is_symlink() || dir.is_symlink() {
        return None;
    }
    let suffix = format!("_{id}.json");
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|kind| kind.is_file())
            || !entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("update_") && n.ends_with(&suffix))
        {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(row) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
            continue;
        };
        if is_update_receipt(&row) && row["update_id"] == id {
            return Some((path, row));
        }
    }
    None
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_ACTION_ID", InputType::Text, None),
        Input::new("AMATERAS_UPDATE_CORRELATION_ID", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        enabled,
    }
}

pub fn matches_not_expected_states(value: &str) -> bool {
    matches!(value, "stopped" | "startup_failed")
}

crate::native::inputs::fields! {
    Payload {
        action_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        exit_code,
        finished_at,
        fleet,
        initiator,
        outcome,
        pid,
        post_update || {},
        pre_update || {},
        runtime_outcomes,
        schema,
        stages,
        steps,
        stop_class,
        update_id,
        user_action,
    }
    Entry {
        code_root,
        code_sha,
        profile,
        state,
    }
    Record {
        argv || [],
        boot_id,
        code_sha,
        code_version,
        finished_at,
        gateway_state,
        kind,
        outcome,
        pid,
        served_profiles,
        stages || [],
        started_at,
        stop_reason,
        update_id,
    }
    Row {
        outcome,
        state,
    }
    Step {
        name,
        ok,
    }
}

pub const CODE_ROOT_MAX_DEPTH: usize = 8;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        gateway_restart,
        update_id,
    }
}

crate::native::inputs::required! {
    Data {
        skips,
        steps,
    }
    Sync {
        refusal,
        warnings,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Argv {
        stash ["stash"],
    }
    Output {
        index_lock ["index.lock"],
    }
    Previous {
        carried_manual_serves ["carried_manual_serves"],
    }
    States {
        down ["down"],
        stale ["stale"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cell {
        outcome,
    }
    Config {
        enabled,
    }
    CurrentLatest {
        update_id,
    }
    CurrentUpdate {
        update_id,
    }
    Data {
        started_at || "",
    }
    Entry {
        identity_pending,
    }
    FreshRecovery {
        serve_units || {},
        skipped => [],
        stale_runtimes => [],
    }
    Identity {
        code_sha,
        code_version,
        pid,
        served_profiles,
    }
    Latest {
        action_id,
    }
    Post {
        sha,
    }
    Pre {
        sha,
    }
    Prior {
        carried_manual_serves || [],
        pending_manual_serves || [],
        plan || {},
    }
    Sync {
        outcome,
        refusal,
        warnings,
    }
}

crate::native::inputs::edits! {
    Data {
        setdefault_followups insert ["followups"] => [],
        setdefault_stages insert ["stages"] => [],
    }
    Record {
        setdefault_followups insert ["followups"] => [],
        setdefault_kind insert ["kind"] => "update",
    }
}

crate::native::inputs::assign! {
    Cell {
        set_outcome ["outcome"],
    }
    Data {
        set_action_id ["action_id"],
        set_correlation_id ["correlation_id"],
        set_finished_at ["finished_at"],
        set_gateway_restart ["gateway_restart"],
        set_initiator ["initiator"] => "desktop",
        set_outcome ["outcome"],
        set_post_update ["post_update"],
        set_update_id ["update_id"],
    }
    GatewayRestart {
        set_settled_from_live_fleet_at ["settled_from_live_fleet_at"],
    }
    Persisted {
        set_serve_units ["serve_units"],
        set_skipped ["skipped"],
        set_stale_runtimes ["stale_runtimes"],
    }
    Receipt {
        set_fleet ["fleet"],
        set_gateway_restart ["gateway_restart"],
        set_kind ["kind"] => "update",
    }
    Record {
        set_boot_id ["boot_id"],
        set_kind ["kind"] => "update",
        set_writer_create_time ["writer_create_time"],
        set_writer_pid ["writer_pid"],
    }
    Result {
        set_fresh_recovery ["fresh_recovery"],
    }
    Row {
        set_served_profiles ["served_profiles"],
    }
}

crate::native::inputs::checks! {
    Cell {
        outcome_is_success ["outcome"] eq => "success",
    }
    Config {
        enabled_is_true ["enabled"] eq => true,
    }
    Record {
        has_finished_at ["finished_at"] truthy,
        outcome_is_not_running ["outcome"] ne => "running",
    }
    Row {
        outcome_is_failed ["outcome"] eq => "failed",
    }
    Step {
        name_is_admission ["name"] eq => "admission",
    }
    Sync {
        has_warnings ["warnings"] truthy,
        outcome_is_not_null ["outcome"] ne => null,
        refusal_is_not_null ["refusal"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_archive_cannot_be_reopened() -> io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("amateras-update-receipt-{}", std::process::id()));
        fs::create_dir(&root)?;
        let mut run = UpdateReceipt::begin("r1", "2026-01-01T12:00:00Z", json!({}))?;
        super::super::update_cmd_common::record_stop(Some(&mut run), "paused", None);
        assert_eq!(run.data()["stop_class"], "paused");
        let path = persist(&root, run.data())?;
        let stale = run.data().clone();
        run.user_action("stash", "apply   changes");
        let done = run.finalize("success", "later", json!({}))?;
        assert_eq!(done["outcome"], "partial");
        assert_eq!(persist(&root, &done)?, path);
        assert!(persist(&root, &stale).is_err());
        assert_eq!(read_run_record(&root, "r1").unwrap().1, done);
        fs::remove_dir_all(root)
    }

    #[test]
    fn other_run_or_package_receipt_is_rejected() {
        assert!(!is_update_receipt(&json!({"plugin_checks":[]})));
        assert!(UpdateReceipt::begin("../x", "start", json!({})).is_err());
        let run = UpdateReceipt::begin("safe", "start", json!({})).unwrap();
        assert!(UpdateReceipt::resume("other", run.data().clone()).is_err());
    }
}
