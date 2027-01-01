//! Owner-local recovery spool. Never discard an entry after a transient database failure.
use super::session_transcript::{transcript_append_kwargs, TranscriptQueue};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        LazyLock, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
pub const TRANSCRIPT_CAP_DROP_REASON: &str = "transcript_cap_drop";
pub const AGENT_HISTORY_REASON: &str = "shutdown-with-unpersisted-agent-history";
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
static REPLAYED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
fn now() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}
pub enum Replay {
    Committed,
    Rejected,
    Retry,
}
#[derive(Default)]
pub struct Report {
    pub recovered: usize,
    pub quarantined: usize,
    pub retained: usize,
    pub cleanup_failed: usize,
}
pub struct Spool {
    dir: PathBuf,
}
impl Spool {
    pub fn open(home: &Path) -> io::Result<Self> {
        if !home.is_absolute() || !home.is_dir() {
            return Err(io::ErrorKind::NotFound.into());
        }
        let dir = home.join("pending_messages");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => {}
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir() => {
            }
            Err(e) => return Err(e),
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { dir })
    }
    fn write_payload(&self, payload: &Value) -> io::Result<PathBuf> {
        let name = format!(
            "pending-{:x}-{:x}-{:x}",
            now().as_nanos(),
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        );
        let path = self.dir.join(format!("{name}.json"));
        let tmp = self.dir.join(format!(".{name}.tmp"));
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        let saved = (|| -> io::Result<()> {
            file.write_all(payload.to_string().as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &path)?;
            if let Ok(dir) = File::open(&self.dir) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();
        if let Err(e) = saved {
            let _ = fs::remove_file(tmp);
            return Err(e);
        }
        Ok(path)
    }
    fn flush(
        &self,
        key: &str,
        value: &Value,
        ts: u64,
        seq: Option<usize>,
        reason: &str,
    ) -> io::Result<PathBuf> {
        let data = match value {
            Value::String(s) => json!({"text":s}),
            Value::Object(_) => value.clone(),
            _ => json!({"text":value.to_string()}),
        };
        let mut payload = json!({"session_key":key,"ts":ts,"reason":reason,"data":data});
        if let Some(n) = seq {
            payload["seq"] = json!(n)
        }
        if value["source"].is_object() {
            payload["source"] = value["source"].clone()
        }
        self.write_payload(&payload)
    }
    pub fn flush_pending_to_file(&self, pending: &BTreeMap<String, Value>, reason: &str) -> usize {
        let ts = now().as_secs();
        pending
            .iter()
            .filter(|(k, v)| !v.is_null() && self.flush(k, v, ts, None, reason).is_ok())
            .count()
    }
    pub fn flush_overflow_to_file(
        &self,
        overflow: &BTreeMap<String, Vec<Value>>,
        reason: &str,
    ) -> usize {
        let ts = now().as_secs();
        overflow
            .iter()
            .filter(|(k, _)| !k.is_empty())
            .map(|(k, events)| {
                events
                    .iter()
                    .enumerate()
                    .filter(|(i, v)| !v.is_null() && self.flush(k, v, ts, Some(*i), reason).is_ok())
                    .count()
            })
            .sum()
    }
    pub fn flush_agent_history_to_file(
        &self,
        session: Option<&str>,
        history: &[Value],
    ) -> io::Result<Option<PathBuf>> {
        if history.is_empty() {
            return Ok(None);
        }
        self.write_payload(&json!({"reason":AGENT_HISTORY_REASON,"issue":"#72680","session_id":session,"count":history.len(),"messages":history})).map(Some)
    }
    pub fn spool_dropped_transcript_message(
        &self,
        id: &str,
        message: &Value,
    ) -> io::Result<PathBuf> {
        self.write_payload(
            &json!({"session_key":id,"reason":TRANSCRIPT_CAP_DROP_REASON,"ts":now().as_secs(),
"seq":SEQUENCE.fetch_add(1,Ordering::Relaxed),"data":{"session_id":id,"message":message}}),
        )
    }
    pub fn enqueue(
        &self,
        queue: &mut TranscriptQueue,
        id: &str,
        message: Value,
    ) -> Result<(), String> {
        queue.enqueue(id, message, |sid, row| {
            self.spool_dropped_transcript_message(sid, row)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
    fn ordered(&self) -> io::Result<Vec<(PathBuf, Value)>> {
        let mut rows = vec![];
        for entry in fs::read_dir(&self.dir)? {
            let file = entry?;
            let path = file.path();
            let name = file.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("pending-")
                || !name.ends_with(".json")
                || !file.file_type()?.is_file()
                || REPLAYED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&path)
            {
                continue;
            }
            let Ok(data) = fs::read_to_string(&path) else {
                continue;
            };
            if let Ok(row) = serde_json::from_str::<Value>(data.trim_start_matches('\u{feff}')) {
                rows.push((path, row))
            }
        }
        let ts = |r: &Value| r["ts"].as_f64().unwrap_or_default();
        let seq = |r: &Value| {
            r.get("seq")
                .map_or(-1.0, |v| v.as_f64().unwrap_or_default())
        };
        rows.sort_by(|(ap, a), (bp, b)| {
            ts(a)
                .total_cmp(&ts(b))
                .then_with(|| seq(a).total_cmp(&seq(b)))
                .then_with(|| ap.cmp(bp))
        });
        Ok(rows)
    }
    /// Call under the profile owner's single-writer lease. Idempotency key is the spool filename.
    pub fn recover_pending_spool(
        &mut self,
        only_transcript: Option<&str>,
        mut replay: impl FnMut(&Path, &str, &Value) -> Replay,
    ) -> io::Result<Report> {
        let mut blocked = HashSet::new();
        let mut report = Report::default();
        for (path, row) in self.ordered()? {
            let id = row["session_key"].as_str().unwrap_or_default();
            let transcript = row["reason"] == TRANSCRIPT_CAP_DROP_REASON;
            if row["reason"] == AGENT_HISTORY_REASON
                || only_transcript.is_some_and(|s| s != id || !transcript)
            {
                continue;
            }
            if id.is_empty() || blocked.contains(id) {
                report.retained += 1;
                continue;
            }
            let data = &row["data"];
            let status = if transcript {
                if data["session_id"] != id || !data["message"].is_object() {
                    report.retained += 1;
                    continue;
                }
                let fields = transcript_append_kwargs(id, &data["message"], row["ts"].as_f64());
                replay(&path, id, &fields)
            } else {
                if data["text"].as_str().is_none_or(str::is_empty) {
                    report.retained += 1;
                    continue;
                }
                replay(&path, id, &row)
            };
            match status {
                Replay::Retry => {
                    blocked.insert(id.to_owned());
                    report.retained += 1
                }
                Replay::Rejected => {
                    if fs::rename(&path, path.with_extension("json.bad")).is_ok() {
                        report.quarantined += 1
                    } else {
                        report.retained += 1
                    }
                }
                Replay::Committed => {
                    report.recovered += 1;
                    if let Err(e) = fs::remove_file(&path) {
                        if e.kind() != io::ErrorKind::NotFound {
                            REPLAYED
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(path);
                            report.cleanup_failed += 1;
                        }
                    }
                }
            }
        }
        Ok(report)
    }
}

// Resolve pending messages against the profile that owned the route at the time of shutdown.
use crate::persistence::conversation::messages::{MessageRepository, NewMessage};
pub trait RecoveryTarget {
    type Store: MessageRepository;
    fn store(&self, session: &str) -> Option<&Self::Store>;
    fn source_key(&self, source: &Value) -> Option<String>;
    fn resolve(&self, key: &str, not_after: Option<f64>) -> io::Result<Option<String>>;
    fn rejected(&self, error: &<Self::Store as MessageRepository>::Error) -> bool;
}
impl Spool {
    pub fn recover_gateway_pending(&mut self, target: &impl RecoveryTarget) -> io::Result<Report> {
        self.recover_pending_spool(None,|_,key,row|{
            let (sid,fields)=if row.get("session_key").is_some(){
                let ts=row["ts"].as_f64();
                let mut sid=row["data"]["session_id"].as_str().filter(|s|!s.is_empty()).map(str::to_owned);
                if sid.is_none(){
                    let alias=row["source"].as_object().and_then(|_|target.source_key(&row["source"]));
                    for k in std::iter::once(key).chain(alias.as_deref().filter(|s|!s.is_empty()&&*s!=key)){
                        match target.resolve(k,ts){
                            Ok(Some(id)) if !id.is_empty()=>{sid=Some(id);break}
                            Ok(_)=>continue,
                            Err(_)=>return Replay::Retry,
                        }
                    }
                }
                let Some(id)=sid else{return Replay::Retry};
                (id,json!({"role":"user","content":row["data"]["text"],"timestamp":ts.unwrap_or_else(||now().as_secs_f64())}))
            }else{(key.into(),row.clone())};
            let Some(repo)=target.store(&sid) else{return Replay::Retry};
            let Ok(message)=NewMessage::from_live(&fields) else{return Replay::Rejected};
            match repo.append(sid.into(),message,None,300.0){
                Ok(_)=>Replay::Committed,
                Err(error) if target.rejected(&error)=>Replay::Rejected,
                Err(_)=>Replay::Retry,
            }
        })
    }
}

crate::native::inputs::fields! {
    Payload {
        reason,
        source,
        ts,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        message,
        session_id => "",
        text => "",
    }
}

crate::native::inputs::assign! {
    Extra {
        set_source ["source"],
    }
}
