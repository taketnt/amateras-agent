use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/gateway/restart", "restart_gateway")
        .router("actions")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/gateway/migrate/plan", "gateway_migrate_plan").router("actions"),
    Route::new("POST", "/api/gateway/migrate", "gateway_migrate").router("actions"),
    Route::new("POST", "/api/gateway/drain", "gateway_drain").router("actions"),
];
pub const STATUS_ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/actions/{name}/status", "get_action_status")
            .router("actions")
            .params(&[
                Param::new("name", Kind::Str, true),
                Param::new("lines", Kind::Int, false).fallback("200"),
                Param::new("action_id", Kind::Str, false),
                Param::new("profile", Kind::Str, false),
            ]),
    ];

pub fn lookup_update_refusal_error_codes(key: &str) -> Option<&'static str> {
    match key {
        "docker" | "image-marker" | "image-marker-invalid" => Some("docker_update_unsupported"),
        "apt" => Some("apt_update_required"),
        "nix" => Some("nix_update_unsupported"),
        _ => None,
    }
}

pub fn matches_allowed_update_channels(value: &str) -> bool {
    matches!(value, "stable" | "canary" | "main")
}

crate::native::inputs::fields! {
    Body {
        action => "drain",
        action_id,
        channel,
        escalate,
        force,
        suppress_notification => false,
    }
}

pub const ACTION_LOG_TAIL_MAX_BYTES: usize = 256 * 1024;
pub const ACTION_LOG_TAIL_INITIAL_CHUNK_BYTES: usize = 8 * 1024;
pub const ACTION_LOG_TAIL_MAX_CHUNK_BYTES: usize = 64 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ActionReceiptSummary {
        action_id,
        finished_at,
        outcome,
    }
    QueriedReceipt {
        action_id,
    }
    Receipt {
        fleet,
        followups,
        outcome,
        post_update || {},
        pre_update || {},
        user_action,
    }
    Stamp {
        update_mechanism ["updateMechanism"],
    }
}

crate::native::inputs::required! {
    Receipt {
        outcome,
    }
    Response {
        waiting_for_idle,
    }
    Result {
        was_draining,
    }
    Row {
        at,
        sha,
    }
    Status {
        held,
    }
    WaitState {
        can_cancel,
        cancelling,
        wait_remaining_s,
        waiting_for_idle,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Response {
        action_id ["action_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Result {
        exit_code,
        pid,
        running,
    }
    Status {
        ahead_of_release ["aheadOfRelease"],
        behind,
        branch,
        commits => [],
        held,
        rollback,
        source_version ["sourceVersion"],
    }
}

crate::native::inputs::assign! {
    Payload {
        set_behind ["behind"],
        set_branch ["branch"],
        set_channel ["channel"],
        set_channel_selectable ["channel_selectable"],
        set_commits ["commits"],
        set_forced ["forced"] => true,
        set_message ["message"],
        set_update_available ["update_available"] => true,
    }
    Report {
        set_gateway_down ["gateway_down"],
        set_lines ["lines"],
        set_messaging_off ["messaging_off"],
        set_routines_paused ["routines_paused"],
        set_undo_archive ["undo_archive"],
    }
    Response {
        set_action_id ["action_id"],
        set_active_work ["active_work"],
        set_can_cancel ["can_cancel"],
        set_cancelled ["cancelled"],
        set_cancelling ["cancelling"],
        set_forced ["forced"],
        set_lines ["lines"],
        set_receipt ["receipt"],
        set_wait_remaining_s ["wait_remaining_s"],
        set_waiting_for_idle ["waiting_for_idle"],
    }
}

crate::native::inputs::checks! {
    Body {
        escalate_is_true ["escalate"] eq => true,
        force_is_true ["force"] eq => true,
    }
    Stamp {
        update_mechanism_is_external ["updateMechanism"] eq => "external",
    }
    Status {
        branch_is_not_null ["branch"] ne => null,
        channel_is_not_null ["channel"] ne => null,
        has_rollback ["rollback"] truthy,
    }
}

crate::native::inputs::normalized! {
    Body {
        action_strip_lower ["action"] trim_lower true false => "drain",
    }
}

use super::_common::settings_owner;
use crate::hermes_cli::{
    web_deps::{Host, Invocation},
    web_server_sessions::Response as Reply,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{self, Read, Seek, SeekFrom},
};

/// Read backwards from a stable end position. Avoid returning a truncated first line.
pub fn tail_lines(reader: &mut (impl Read + Seek), count: usize) -> io::Result<Vec<String>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let size = reader.seek(SeekFrom::End(0))?;
    let floor = size.saturating_sub(ACTION_LOG_TAIL_MAX_BYTES as u64);
    let mut offset = size;
    let mut chunk = ACTION_LOG_TAIL_INITIAL_CHUNK_BYTES;
    let mut lines = 0;
    let mut chunks = Vec::new();
    while offset > floor && lines <= count {
        let len = chunk.min((offset - floor) as usize);
        offset -= len as u64;
        reader.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0; len];
        reader.read_exact(&mut buf)?;
        lines += buf.iter().filter(|&&b| b == b'\n').count();
        chunks.push(buf);
        chunk = (chunk * 2).min(ACTION_LOG_TAIL_MAX_CHUNK_BYTES);
    }
    let mut partial = false;
    if offset > 0 {
        reader.seek(SeekFrom::Start(offset - 1))?;
        let mut byte = [0];
        reader.read_exact(&mut byte)?;
        partial = byte[0] != b'\n';
    }
    chunks.reverse();
    let bytes = chunks.concat();
    let decoded = String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut result = decoded
        .split_terminator([
            '\n', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
        ])
        .skip(usize::from(partial))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    result.drain(..result.len().saturating_sub(count));
    Ok(result)
}
pub fn action_log(name: &str) -> Option<String> {
    match name {
        "gateway-restart" | "gateway-start" | "gateway-stop" | "gateway-migrate" => {
            Some(format!("{name}.log"))
        }
        "doctor" | "security-audit" | "backup" | "checkpoints-prune" | "skills-install"
        | "skills-uninstall" | "skills-update" | "curator-run" | "prompt-size" | "dump"
        | "config-migrate" | "tools-post-setup" | "computer-use-grant" => {
            Some(format!("action-{name}.log"))
        }
        _ => None,
    }
}
#[derive(Default)]
pub struct Progress {
    pub running: bool,
    pub exit_code: Option<i32>,
    pub pid: Option<u32>,
}
pub trait LogReader: Read + Seek {}
impl<T: Read + Seek> LogReader for T {}
pub type Observation<'a> = (Progress, Option<Box<dyn LogReader + 'a>>);
pub trait ActionSource {
    /// Return the process and its log from the same authorized profile and invocation.
    fn observe(&self, name: &str, file: &str) -> Result<Observation<'_>, u16>;
}
pub struct ActionStatus<'a> {
    pub profiles: BTreeMap<String, &'a dyn ActionSource>,
    pub default_profile: &'a str,
}
impl Host for ActionStatus<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        call.request.route.method == "GET"
            && call.request.route.operation == "get_action_status"
            && settings_owner(call, self.default_profile).is_ok()
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let name = args["name"].as_str().ok_or(404u16)?;
        let file = action_log(name).ok_or(404u16)?;
        let count = args["lines"].as_i64().unwrap_or(200).clamp(1, 2000) as usize;
        let source = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let (progress, reader) = source.observe(name, &file)?;
        let lines = reader
            .and_then(|mut r| tail_lines(&mut r, count).ok())
            .unwrap_or_default();
        Ok(
            json!({"name":name,"running":progress.running,"pid":progress.pid,"exit_code":progress.exit_code.filter(|_|!progress.running),"lines":lines}),
        )
    }
}
