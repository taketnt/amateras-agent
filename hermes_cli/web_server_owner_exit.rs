//! Supersession check for an explicitly managed, isolated backend.
use super::web_server_skew_exit::Watchdog;
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const DEFAULT_OWNER_POLL_S: u64 = 15;
const SETTLE: Duration = Duration::from_secs(180);

fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid(doc: &Value, id: &str) -> bool {
    let Some(nonce) = doc["spawnNonce"].as_str() else {
        return false;
    };
    // These are the version-2 desktop wire field names. Never open paths from the lock.
    let bounded = [
        "profile",
        "hermesPath",
        "hermesHome",
        "logPath",
        "startedAt",
    ]
    .iter()
    .all(|key| {
        doc[*key]
            .as_str()
            .is_some_and(|s| s.chars().count() <= 1024)
    });
    doc["schemaVersion"] == 2
        && doc["protocolVersion"] == 1
        && doc["ownershipId"] == id
        && hex(id, 32)
        && hex(nonce, 16)
        && doc["tokenFingerprint"].as_str().is_some_and(|s| hex(s, 32))
        && matches!(doc["pid"].as_u64(), Some(1..=4_194_304))
        && matches!(doc["port"].as_u64(), Some(0..=65535))
        && bounded
        && doc["logPath"]
            .as_str()
            .is_some_and(|path| path.ends_with(&format!("/{id}/{nonce}.log")))
}

pub fn read_valid_backend_lock(path: &Path) -> Option<Value> {
    let id = path.parent()?.file_name()?.to_str()?;
    if !hex(id, 32) || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(65_537)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 65_536 {
        return None;
    }
    let doc = serde_json::from_slice(&bytes).ok()?;
    valid(&doc, id).then_some(doc)
}

pub fn should_retire_superseded(lock: Option<&Value>, mine: &str, age: Duration) -> bool {
    age >= SETTLE
        && hex(mine, 16)
        && lock.is_some_and(|v| {
            let id = v["ownershipId"].as_str().unwrap_or_default();
            valid(v, id) && v["spawnNonce"] != mine
        })
}

pub fn start_owner_watchdog(
    watchdog: Watchdog,
    lock_path: PathBuf,
    nonce: String,
) -> io::Result<JoinHandle<()>> {
    let started = Instant::now();
    watchdog.start(
        "ssh-isolated-owner-watchdog",
        move || {
            let lock = read_valid_backend_lock(&lock_path)?;
            should_retire_superseded(Some(&lock), &nonce, started.elapsed())
                .then(|| "A later desktop spawn owns this isolated backend slot.".into())
        },
        || true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_another_valid_owner_after_settling_can_retire_the_backend() {
        let id = "a".repeat(32);
        let mine = "b".repeat(16);
        let other = "c".repeat(16);
        let mut lock = json!({
            "schemaVersion":2, "protocolVersion":1, "ownershipId":id,
            "spawnNonce":other, "tokenFingerprint":"d".repeat(32), "pid":1, "port":0,
            "profile":"default", "hermesPath":"", "hermesHome":"", "startedAt":"",
            "logPath":format!("/{id}/{other}.log")
        });
        assert!(!should_retire_superseded(None, &mine, SETTLE));
        assert!(!should_retire_superseded(
            Some(&lock),
            &mine,
            Duration::from_secs(179)
        ));
        assert!(!should_retire_superseded(Some(&lock), &other, SETTLE));
        assert!(should_retire_superseded(Some(&lock), &mine, SETTLE));
        lock["port"] = json!(65536);
        assert!(!should_retire_superseded(Some(&lock), &mine, SETTLE));
    }
}
