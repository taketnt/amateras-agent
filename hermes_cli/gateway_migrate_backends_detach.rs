//! Detached backend migration and refusal records for an authorized local home.
use super::gateway_migrate_backends_lock as lock;
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const REFUSED_NAME: &str = "detached-refused.json";
pub const EXIT_UNCONFIRMED: i32 = 7;

#[derive(Default)]
pub struct Args {
    pub restore: bool,
    pub force_interrupt: bool,
    pub expect: Option<String>,
    pub json: bool,
}

impl Args {
    fn mode(&self) -> &'static str {
        if self.restore {
            "restore"
        } else {
            "apply"
        }
    }
}

pub fn log_path(home: &Path) -> PathBuf {
    home.join("logs/backend-migration.log")
}

pub fn detached_flags(args: &Args, home: &Path, root: &Path) -> Vec<String> {
    let mut flags = Vec::new();
    let profile = if home == root {
        Some("default")
    } else if home.parent().is_some_and(|p| p.ends_with("profiles")) {
        home.file_name().and_then(|n| n.to_str()).filter(|s| {
            s.len() <= 64
                && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
    } else {
        None
    };
    if let Some(name) = profile {
        flags.extend(["-p".to_owned(), name.to_owned()]);
    }
    flags.extend(["gateway", "migrate", "--backends"].map(str::to_owned));
    flags.push(format!("--{}", args.mode()));
    flags.extend(["--yes", "--detached-run"].map(str::to_owned));
    if !args.restore {
        if args.force_interrupt {
            flags.push("--force-interrupt".into());
        }
        if let Some(expect) = args.expect.as_ref().filter(|s| !s.is_empty()) {
            flags.extend(["--expect".to_owned(), expect.clone()]);
        }
    }
    flags
}

/// Host must enforce explicit approval and return only public location metadata or a safe message.
pub trait Host {
    fn random(&self, bytes: &mut [u8; 8]) -> io::Result<()>;
    fn spawn_detached(&self, home: &Path, flags: &[String], log: &Path) -> Result<Value, String>;
}

pub fn detach(
    host: &impl Host,
    home: &Path,
    root: &Path,
    args: &Args,
    timeout: Option<Duration>,
) -> io::Result<(i32, String)> {
    let token = lock::new_ack_token(|bytes| host.random(bytes))?;
    let log = log_path(home);
    let mut flags = detached_flags(args, home, root);
    flags.extend(["--detached-ack".to_owned(), token.clone()]);
    let mode = args.mode();
    let location = match host.spawn_detached(home, &flags, &log) {
        Ok(location) => location,
        Err(reason) => {
            let msg = if args.json {
                json!({"detached":false,"mode":mode,"outcome":"refused","message":reason})
                    .to_string()
            } else {
                format!("✗ Not started in the background: {reason}. Nothing changed.")
            };
            return Ok((3, msg));
        }
    };
    let ack = lock::wait_ack(home, &token, timeout);
    if ack.as_ref().is_some_and(|v| v["locked"] != true) {
        return Ok((3, lock::print_busy(home, root, args.json, mode)));
    }
    let confirmed = ack.is_some();
    let outcome = if confirmed { "started" } else { "unconfirmed" };
    let msg = if args.json {
        let mut row =
            json!({"detached":true,"mode":mode,"confirmed":confirmed,"outcome":outcome,"log":log});
        for key in ["pid", "unit", "scope"] {
            if let Some(value) = location.get(key) {
                row[key] = value.clone();
            }
        }
        row.to_string()
    } else {
        let status = lock::status_command(home, root, cfg!(windows));
        let what = if args.restore { "restore" } else { "migration" };
        let state = if confirmed {
            "started"
        } else {
            "start unconfirmed, outcome unknown"
        };
        format!(
            "→ Backend {what} {state}.\n  Follow it with: {status}   (log: {})",
            log.display()
        )
    };
    Ok((if confirmed { 0 } else { EXIT_UNCONFIRMED }, msg))
}

fn refused_path(home: &Path) -> PathBuf {
    home.join("backend_migration").join(REFUSED_NAME)
}

pub struct Refusal<'a> {
    pub restore: bool,
    pub reason: &'a str,
    pub exit_code: i32,
    pub old_address: &'a str,
    pub new_address: &'a str,
    pub manual_steps: &'a [String],
}

pub fn record_refusal(home: &Path, r: &Refusal<'_>, now: f64) -> io::Result<()> {
    if !now.is_finite() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid timestamp",
        ));
    }
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
    let parent = home.join("backend_migration");
    if !parent.try_exists()? {
        dir.create(&parent)?;
    }
    if parent.is_symlink() || !parent.is_dir() || refused_path(home).is_symlink() {
        return Err(io::Error::other("unsafe migration record location"));
    }
    let mode = if r.restore { "restore" } else { "apply" };
    let row = json!({"mode":mode,"reason":r.reason,"exit_code":r.exit_code,"at":now,
        "pid":std::process::id(),"old_address":r.old_address,"new_address":r.new_address,
        "manual_steps":r.manual_steps});
    atomic_json_write_with(
        &refused_path(home),
        &row,
        &WriteOptions {
            mode: Some(0o600),
            create_mode: Some(0o600),
            ..Default::default()
        },
        false,
        true,
    )
}

pub fn clear_refusal(home: &Path) -> io::Result<()> {
    if home.join("backend_migration").is_symlink() {
        return Err(io::Error::other("unsafe migration directory"));
    }
    match fs::remove_file(refused_path(home)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn read_refusal(home: &Path) -> Option<Value> {
    let row = crate::gateway::status::read_json_file(&refused_path(home), false)?;
    row["at"].is_number().then_some(row)
}

pub fn refusal_status(r: &Value, manifest: Option<&Value>) -> Option<Value> {
    let at = r["at"].as_f64()?;
    if let Some(m) = manifest {
        let last = m["finished_at"]
            .as_f64()
            .filter(|v| *v != 0.0)
            .or_else(|| m["started_at"].as_f64())
            .unwrap_or_default();
        if m["state"] == "running" || last > at {
            return None;
        }
    }
    let what = if r["mode"] == "restore" {
        "restore"
    } else {
        "migration"
    };
    let message = format!(
        "the background {what} did not start (exit {}): {}. Nothing changed",
        r["exit_code"],
        r["reason"].as_str().unwrap_or_default()
    );
    Some(
        json!({"state":"failed","step":"preflight","steps":[{"name":"preflight","state":"failed"}],
        "message":message, "old_address":r["old_address"].as_str().unwrap_or_default(),
        "new_address":r["new_address"].as_str().unwrap_or_default(),
        "started_at":at,"finished_at":at,"refused":true,
        "manual_steps":r["manual_steps"].as_array().cloned().unwrap_or_default()}),
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        at,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        finished_at,
        started_at || 0.0,
        state,
    }
}

crate::native::inputs::required! {
    Refusal {
        at,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Manifest {
        finished_at_or_started_at ["finished_at", "started_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ack {
        locked,
    }
    Refusal {
        mode,
        reason,
    }
}

crate::native::inputs::checks! {
    Manifest {
        state_is_running ["state"] eq => "running",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_ignores_apply_options() {
        let args = Args {
            restore: true,
            force_interrupt: true,
            expect: Some("revision".into()),
            json: true,
        };
        let flags = detached_flags(&args, Path::new("root/profiles/team"), Path::new("root"));
        assert_eq!(
            flags,
            [
                "-p",
                "team",
                "gateway",
                "migrate",
                "--backends",
                "--restore",
                "--yes",
                "--detached-run"
            ]
        );
    }

    #[test]
    fn refusal_loses_to_live_or_later_runs() {
        let r = json!({"at":5,"exit_code":3,"reason":"busy"});
        assert!(refusal_status(&r, Some(&json!({"state":"running"}))).is_none());
        assert!(refusal_status(&r, Some(&json!({"finished_at":6}))).is_none());
        assert_eq!(
            refusal_status(&r, Some(&json!({"finished_at":5}))).unwrap()["state"],
            "failed"
        );
    }
}
