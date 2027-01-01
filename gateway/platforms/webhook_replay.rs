//! Process-serialized delivery receipts with atomic replacement. Never treat corruption as an empty ledger.
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::json;
use std::{collections::BTreeMap, fs, io, path::Path, sync::Mutex};
pub const LEDGER_FILENAME: &str = "webhook_replay_receipts.json";
pub const MAX_RECEIPTS: usize = 4096;
static LOCK: Mutex<()> = Mutex::new(());
#[derive(Debug, Clone, Copy)]
pub struct Receipt {
    pub fresh: bool,
    pub at: f64,
}
type Ledger = BTreeMap<String, f64>;
fn key(route: &str, id: &str) -> String {
    format!("{}:{route}:{id}", route.chars().count())
}
fn read(path: &Path) -> io::Result<Ledger> {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Ledger::new()),
        Err(e) => return Err(e),
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
fn save(path: &Path, ledger: &Ledger) -> io::Result<()> {
    atomic_json_write_with(
        path,
        &json!(ledger),
        &WriteOptions {
            mode: Some(0o600),
            create_mode: Some(0o600),
            ..Default::default()
        },
        false,
        false,
    )
}
pub fn claim(home: &Path, route: &str, id: &str, now: f64, ttl: f64) -> io::Result<Receipt> {
    if !now.is_finite() || !ttl.is_finite() || ttl <= 0.0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid receipt time or lifetime",
        ));
    }
    let path = home.join(LEDGER_FILENAME);
    let _lock = LOCK
        .lock()
        .map_err(|_| io::Error::other("receipt lock poisoned"))?;
    let mut receipts = read(&path)?;
    receipts.retain(|_, t| now - *t < ttl);
    let k = key(route, id);
    if let Some(&at) = receipts.get(&k) {
        return Ok(Receipt { fresh: false, at });
    }
    if receipts.len() >= MAX_RECEIPTS {
        let mut sorted: Vec<_> = receipts.into_iter().collect();
        sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
        receipts = sorted.into_iter().take(MAX_RECEIPTS - 1).collect();
    }
    receipts.insert(k, now);
    save(&path, &receipts)?;
    Ok(Receipt {
        fresh: true,
        at: now,
    })
}
pub fn release(home: &Path, route: &str, ids: &[String]) -> io::Result<()> {
    let path = home.join(LEDGER_FILENAME);
    let _lock = LOCK
        .lock()
        .map_err(|_| io::Error::other("receipt lock poisoned"))?;
    let mut receipts = read(&path)?;
    let before = receipts.len();
    for id in ids {
        receipts.remove(&key(route, id));
    }
    if before != receipts.len() {
        save(&path, &receipts)?
    }
    Ok(())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Receipt {
        fresh,
        at,
    }
}

crate::native::failure::named! {
    LedgerUnavailable: ["OSError", "Exception"],
}
