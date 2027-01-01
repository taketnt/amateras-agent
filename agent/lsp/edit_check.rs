//! Asynchronous per-file checks over immutable write snapshots. The host
//! supplies a language server lease whose operations honor the given budgets.
use super::{
    noise, range_shift,
    sync_diagnostics::{self, Client, RequestError},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{mpsc, Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
pub const WRITE_BUDGET: Duration = Duration::from_millis(80);
pub const INLINE_GRACE: Duration = Duration::from_millis(80);
pub fn inline_wait(started: Option<Instant>) -> Duration {
    started.map_or(INLINE_GRACE, |s| {
        WRITE_BUDGET.saturating_sub(s.elapsed()).min(INLINE_GRACE)
    })
}
fn as_disk_read(s: &str) -> String {
    s.strip_prefix('\u{feff}')
        .unwrap_or(s)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}
fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(as_disk_read(s).as_bytes()).into()
}
pub fn diagnostic_key(d: &Value) -> String {
    let pos = |key: &str| {
        let p = &d["range"][key];
        format!(
            "{}:{}",
            p["line"].as_i64().unwrap_or(0),
            p["character"].as_i64().unwrap_or(0)
        )
    };
    let field = |k: &str| match &d[k] {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    format!(
        "{}\0{}\0{}\0{}\0{}-{}",
        d["severity"].as_u64().unwrap_or(1).max(1),
        field("code"),
        field("source"),
        field("message").trim(),
        pos("start"),
        pos("end")
    )
}
pub type Verdict = Option<Vec<Value>>;
#[derive(Clone, Debug, Default)]
pub struct Note {
    pub baseline_text: Option<String>,
    pub data: Value,
}
#[derive(Clone, Debug, Default)]
pub struct CheckResult {
    pub diagnostics: Verdict,
    pub baseline_text: Option<String>,
    pub superseded: bool,
    pub carry: Vec<Note>,
}
pub trait EditClient: Client + Send {
    fn seeds_first_push(&self) -> bool {
        false
    }
    fn document_text(&self, path: &str) -> Option<String>;
    /// None means load the file as it currently exists on disk.
    fn open_file(&mut self, path: &str, text: Option<&str>) -> Result<i64, String>;
    fn save_file(&mut self, path: &str) -> Result<(), String>;
    fn wait_for_seed(&mut self, _path: &str, _timeout: Duration) -> Result<Verdict, String> {
        Ok(None)
    }
    fn fresh_diagnostics(
        &mut self,
        path: &str,
        version: i64,
        timeout: Duration,
    ) -> Result<Verdict, String>;
    fn mark_broken(&mut self, _path: &str, _reason: &str) {}
    fn report(&mut self, _path: &str, _count: Option<usize>) {}
}
fn verdict(
    c: &mut dyn EditClient,
    path: &str,
    version: i64,
    budget: Duration,
) -> Result<Verdict, String> {
    match sync_diagnostics::request(c, path, budget) {
        Ok(Some(diags)) => Ok(Some(diags)),
        Err(RequestError::Timeout) => Ok(None),
        _ => c.fresh_diagnostics(path, version, budget),
    }
}
struct Pending {
    owner: Option<String>,
    baseline: Option<String>,
    post: Option<String>,
    carry: Vec<Note>,
    superseded: bool,
    previous: Verdict,
    budget: Duration,
    client: Option<Box<dyn EditClient>>,
    send: mpsc::Sender<CheckResult>,
}
struct Cached {
    server: String,
    digest: [u8; 32],
    rows: Vec<Value>,
}
#[derive(Default)]
struct State {
    cache: HashMap<String, Cached>,
    order: VecDeque<String>,
    queues: HashMap<String, VecDeque<Pending>>,
}
#[derive(Default, Clone)]
pub struct EditChecks(Arc<Mutex<State>>);
impl EditChecks {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn remember(&self, path: &str, server: &str, text: &str, rows: &[Value]) {
        let cached = Cached {
            server: server.into(),
            digest: digest(text),
            rows: rows.to_vec(),
        };
        let mut state = self.lock();
        state.order.retain(|s| s != path);
        state.order.push_back(path.into());
        state.cache.insert(path.into(), cached);
        if state.order.len() > 256 {
            if let Some(old) = state.order.pop_front() {
                state.cache.remove(&old);
            }
        }
    }
    pub fn recall(&self, path: &str, server: &str, text: &str) -> Verdict {
        let key = digest(text);
        self.lock()
            .cache
            .get(path)
            .filter(|c| c.server == server && c.digest == key)
            .map(|c| c.rows.clone())
    }
    /// One worker per active file. The receiver can outlive the inline wait.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        path: &str,
        client: Box<dyn EditClient>,
        pre: Option<String>,
        post: Option<String>,
        owner: Option<String>,
        mut carry: Vec<Note>,
        budget: Duration,
    ) -> std::io::Result<mpsc::Receiver<CheckResult>> {
        let path = std::path::absolute(path)?.to_string_lossy().into_owned();
        let (send, receive) = mpsc::channel();
        let mut state = self.lock();
        let queue = state.queues.entry(path.clone()).or_default();
        let mut baseline = carry
            .first()
            .map(|n| n.baseline_text.clone())
            .unwrap_or(pre);
        let owner = owner.filter(|s| !s.is_empty());
        if owner.is_some() {
            if let Some(prev) = queue.iter_mut().rev().find(|p| p.owner == owner) {
                prev.superseded = true;
                baseline = prev.baseline.clone();
                prev.carry.append(&mut carry);
                carry = std::mem::take(&mut prev.carry);
            }
        }
        queue.push_back(Pending {
            owner,
            baseline,
            post,
            carry,
            superseded: false,
            previous: None,
            budget,
            client: Some(client),
            send,
        });
        if queue.len() == 1 {
            let this = self.clone();
            let key = path.clone();
            if let Err(e) = std::thread::Builder::new()
                .name("lsp-edit".into())
                .spawn(move || this.run(key))
            {
                state.queues.remove(&path);
                return Err(e);
            }
        }
        Ok(receive)
    }
    fn run(&self, path: String) {
        loop {
            let (mut client, baseline, post, skip, budget) = {
                let mut state = self.lock();
                let item = state.queues.get_mut(&path).unwrap().front_mut().unwrap();
                (
                    item.client.take().unwrap(),
                    item.baseline.clone(),
                    item.post.clone(),
                    item.superseded,
                    item.budget,
                )
            };
            let result = if skip {
                None
            } else {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let c = &mut *client;
                    let checked =
                        self.check(c, &path, baseline.as_deref(), post.as_deref(), budget);
                    let newest = self
                        .lock()
                        .queues
                        .get(&path)
                        .and_then(|q| q.back())
                        .and_then(|p| p.post.clone());
                    let sync = match newest {
                        Some(s)
                            if c.document_text(&path).as_deref()
                                != Some(as_disk_read(&s).as_str()) =>
                        {
                            c.open_file(&path, Some(&s)).map(drop)
                        }
                        None => {
                            let _ = c.open_file(&path, None);
                            Ok(())
                        }
                        _ => Ok(()),
                    };
                    let rows = match checked.and_then(|v| sync.map(|_| v)) {
                        Ok(v) => v,
                        Err(e) => {
                            c.mark_broken(&path, &e);
                            None
                        }
                    };
                    c.report(&path, rows.as_ref().map(Vec::len));
                    rows
                }))
                .unwrap_or(None)
            };
            let mut state = self.lock();
            let queue = state.queues.get_mut(&path).unwrap();
            let item = queue.pop_front().unwrap();
            let diagnostics = result.or(item.previous);
            if item.superseded {
                if let Some(next) = queue.iter_mut().find(|p| p.owner == item.owner) {
                    next.previous = diagnostics.clone();
                }
            }
            let carry = if diagnostics.is_none() && !item.superseded {
                item.carry
            } else {
                Vec::new()
            };
            let _ = item.send.send(CheckResult {
                diagnostics,
                baseline_text: baseline,
                superseded: item.superseded,
                carry,
            });
            if queue.is_empty() {
                state.queues.remove(&path);
                break;
            }
        }
    }
    fn check(
        &self,
        c: &mut dyn EditClient,
        path: &str,
        baseline: Option<&str>,
        post: Option<&str>,
        budget: Duration,
    ) -> Result<Verdict, String> {
        let server = c.server_id().to_owned();
        if c.seeds_first_push()
            && c.document_text(path).is_none()
            && !sync_diagnostics::supported(c)
        {
            let seed = if c.open_file(path, baseline.or(post))? == 0 {
                c.wait_for_seed(path, budget)?
            } else {
                None
            };
            let Some(before) = baseline else {
                return Ok(noise::drop_mixin_self_attributes(path, post, seed));
            };
            if let Some(rows) = seed {
                self.remember(path, &server, before, &rows);
            }
        }
        let version = c.open_file(path, post)?;
        c.save_file(path)?;
        let Some(mut rows) = verdict(c, path, version, budget)? else {
            return Ok(None);
        };
        let synced = c.document_text(path);
        if let Some(after) = synced.as_deref() {
            let old = baseline.filter(|_| !rows.is_empty());
            let prior = if let Some(before) = old {
                match self.recall(path, &server, before) {
                    Some(hit) => hit,
                    None => {
                        let version = c.open_file(path, Some(before))?;
                        verdict(c, path, version, budget)?.unwrap_or_default()
                    }
                }
            } else {
                vec![]
            };
            self.remember(path, &server, after, &rows);
            if let Some(before) = old.filter(|_| !prior.is_empty()) {
                let mapped = range_shift::shift_baseline(
                    &prior,
                    range_shift::build_line_shift(before, after),
                );
                let seen = mapped.iter().map(diagnostic_key).collect::<HashSet<_>>();
                rows.retain(|d| !seen.contains(&diagnostic_key(d)));
            }
        }
        Ok(noise::drop_mixin_self_attributes(
            path,
            synced.as_deref(),
            Some(rows),
        ))
    }
}

pub const VERDICT_CAP: usize = 256;
pub const SPAWN_CEILING: f64 = 60.0;
