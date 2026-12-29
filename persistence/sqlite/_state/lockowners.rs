//! Snapshot Linux SQLite write locks without opening the database.
use super::{
    common::{canonical, stat_db_file_identity},
    holders::{describe_holder_pid, with_suffix},
};
use std::{collections::HashMap, fs, path::Path};
const PENDING: u64 = 0x40000000;
pub fn describe_range(sidecar: &str, start: u64, end: u64) -> String {
    if sidecar == "-shm" {
        if start == end {
            match start {
                120 => return "WAL write".into(),
                121 => return "WAL checkpoint".into(),
                122 => return "WAL recover".into(),
                128 => return "shm dead-man switch".into(),
                123..=127 => return format!("WAL read slot {}", start - 123),
                _ => {}
            }
        }
        return format!("shm bytes {start}-{end}");
    }
    if start == end && start == PENDING {
        return "PENDING".into();
    }
    if start == end && start == PENDING + 1 {
        return "RESERVED".into();
    }
    if start == PENDING + 2 {
        return "SHARED range".into();
    }
    format!("db bytes {start}-{end}")
}
pub fn parse_proc_locks(
    raw: &str,
    inodes: &HashMap<(u64, u64), String>,
) -> Vec<(i64, String, String)> {
    raw.lines()
        .filter_map(|line| {
            let f = line.split_whitespace().collect::<Vec<_>>();
            if f.len() < 8 || f[1] == "->" || f[3] != "WRITE" {
                return None;
            }
            let mut parts = f[5].split(':');
            let major = u32::from_str_radix(parts.next()?, 16).ok()? as u64;
            let minor = u32::from_str_radix(parts.next()?, 16).ok()? as u64;
            let ino = parts.next()?.parse().ok()?;
            if parts.next().is_some() {
                return None;
            }
            let dev = (minor & 255)
                | ((major & 4095) << 8)
                | ((minor & !255) << 12)
                | ((major & !4095) << 32);
            let sidecar = inodes.get(&(dev, ino))?;
            let start = f[6].parse().ok()?;
            let end = if f[7] == "EOF" {
                start
            } else {
                f[7].parse().ok()?
            };
            Some((
                f[4].parse().ok()?,
                describe_range(sidecar, start, end),
                sidecar.clone(),
            ))
        })
        .collect()
}
pub fn state_db_write_lock_holders(path: &Path) -> Vec<String> {
    if !cfg!(target_os = "linux") {
        return vec![];
    }
    let base = canonical(path);
    let mut ids = HashMap::new();
    for s in ["", "-wal", "-shm"] {
        if let Some(id) = stat_db_file_identity(&with_suffix(&base, s)) {
            ids.insert(id, s.into());
        }
    }
    let mut held = Vec::new();
    for _ in 0..3 {
        let Ok(text) = fs::read_to_string("/proc/locks") else {
            break;
        };
        for h in parse_proc_locks(&text, &ids) {
            if !held.contains(&h) {
                held.push(h)
            }
        }
    }
    held.into_iter()
        .map(|(pid, kind, suffix)| {
            let who = if pid > 0 {
                describe_holder_pid(pid as u32)
            } else {
                "OFD lock, owner pid not exported by the kernel".into()
            };
            let name = base.file_name().unwrap_or_default().to_string_lossy();
            format!("{who} holds {kind} lock on {name}{suffix}")
        })
        .collect()
}
pub fn log_write_lock_holders(path: &Path, patience_s: f64) {
    let holds = state_db_write_lock_holders(path);
    let detail = if holds.is_empty() {
        "no write lock visible at the deadline".to_owned()
    } else {
        holds.join(" | ")
    };
    eprintln!(
        "state.db write lock unavailable for {patience_s:.0}s ({:?}) {detail}",
        path.file_name()
    );
}
