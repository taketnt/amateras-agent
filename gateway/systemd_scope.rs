//! Compute a worker memory ceiling from the enclosing cgroup and explicit host limits.
use std::{fs, path::Path};
const MIB: u64 = 1024 * 1024;
pub const MIN_WORKER_MEMORY_MAX_BYTES: u64 = 64 * MIB;
pub fn enclosing_cgroup_limits() -> Vec<u64> {
    let Some(leaf) = super::cgroup_cleanup::own_cgroup_path() else {
        return Vec::new();
    };
    leaf.ancestors()
        .take_while(|p| p.starts_with(Path::new("/sys/fs/cgroup")))
        .filter_map(|dir| {
            fs::read_to_string(dir.join("memory.max"))
                .ok()?
                .trim_start_matches('\u{feff}')
                .trim()
                .parse::<u64>()
                .ok()
        })
        .filter(|n| *n >= MIN_WORKER_MEMORY_MAX_BYTES)
        .collect()
}
pub fn worker_memory_max_bytes(
    physical: Option<u64>,
    limits: &[u64],
    overrides_mb: &[&str],
) -> u64 {
    let available = physical.map(|total| {
        let reserve = (total / 2).min((2048 * MIB).max(total / 10));
        (total - reserve).max(MIN_WORKER_MEMORY_MAX_BYTES)
    });
    let host = limits
        .iter()
        .copied()
        .filter(|n| *n >= MIN_WORKER_MEMORY_MAX_BYTES)
        .chain(available)
        .min()
        .unwrap_or(1024 * MIB);
    overrides_mb
        .iter()
        .filter_map(|s| s.trim().parse::<u64>().ok()?.checked_mul(MIB))
        .filter(|n| *n >= MIN_WORKER_MEMORY_MAX_BYTES)
        .fold(host, u64::min)
}
pub fn systemd_scope_argv(
    binary: &str,
    unit: &str,
    argv: &[String],
    limit: Option<u64>,
    no_expand: bool,
) -> Vec<String> {
    let mut args = vec![
        binary.to_owned(),
        "--user".into(),
        "--scope".into(),
        "--quiet".into(),
    ];
    if no_expand {
        args.push("--expand-environment=no".into())
    }
    args.extend(
        [
            "--unit",
            unit,
            "--collect",
            "--property",
            "MemoryAccounting=yes",
        ]
        .map(str::to_owned),
    );
    if let Some(bytes) = limit {
        args.extend(["--property".into(), format!("MemoryMax={bytes}")])
    }
    args.push("--".into());
    args.extend_from_slice(argv);
    args
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("INVOCATION_ID", InputType::Text, None),
        Input::new("_AMATERAS_GATEWAY", InputType::Text, None),
    ]
};

crate::native::failure::named! {
    RestartSafeScopeUnavailable: ["RuntimeError", "Exception"],
}

pub const SYSTEMD_SCOPE_PROBE_TTL_SECONDS: f64 = 60.0;
pub const DEFAULT_WORKER_MEMORY_MAX_BYTES: usize = 1024 * 1024 * 1024;
pub const HOST_MEMORY_RESERVE_BYTES: usize = 2 * 1024 * 1024 * 1024;

crate::native::inputs::edits! {
    BaseEnv {
        pop_dbus_session_bus_address remove ["DBUS_SESSION_BUS_ADDRESS"] => null,
    }
}
