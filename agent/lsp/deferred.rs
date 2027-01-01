use super::{client::as_disk_read, edit_check::Note};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
pub const TURN_END_WAIT: Duration = Duration::from_secs(5);
#[derive(Default)]
struct State {
    queued: VecDeque<(String, VecDeque<(String, Note)>)>,
    pending: HashMap<String, usize>,
    writes: VecDeque<(String, [u8; 32])>,
}
#[derive(Default, Clone)]
pub struct Deferred(Arc<(Mutex<State>, Condvar)>);
pub struct Pending(Deferred, String);
impl Drop for Pending {
    fn drop(&mut self) {
        let (m, c) = &*self.0 .0;
        let mut s = m.lock().unwrap();
        if let Some(n) = s.pending.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                s.pending.remove(&self.1);
            }
        }
        c.notify_all();
    }
}
impl Deferred {
    pub fn track_pending(&self, owner: &str) -> Pending {
        *self
            .0
             .0
            .lock()
            .unwrap()
            .pending
            .entry(owner.into())
            .or_default() += 1;
        Pending(self.clone(), owner.into())
    }
    pub fn post(&self, owner: &str, path: &str, mut note: Note) {
        if owner.is_empty() {
            return;
        }
        let mut s = self.0 .0.lock().unwrap();
        let mut q = s
            .queued
            .iter()
            .position(|v| v.0 == owner)
            .and_then(|i| s.queued.remove(i))
            .map(|v| v.1)
            .unwrap_or_default();
        if let Some((_, old)) = q.iter().position(|v| v.0 == path).and_then(|i| q.remove(i)) {
            if old.data != note.data {
                note.data = format!(
                    "{}\n\n{}",
                    old.data.as_str().unwrap_or_default(),
                    note.data.as_str().unwrap_or_default()
                )
                .into();
                note.baseline_text = old.baseline_text;
            }
        }
        q.push_back((path.into(), note));
        if q.len() > 32 {
            q.pop_front();
        }
        s.queued.push_back((owner.into(), q));
        if s.queued.len() > 64 {
            s.queued.pop_front();
        }
    }
    pub fn take(&self, owner: &str, path: &str) -> Option<Note> {
        let mut s = self.0 .0.lock().unwrap();
        let q = &mut s.queued.iter_mut().find(|v| v.0 == owner)?.1;
        q.remove(q.iter().position(|v| v.0 == path)?).map(|v| v.1)
    }
    pub fn record_write(&self, path: &str, text: &str) {
        let mut s = self.0 .0.lock().unwrap();
        s.writes.retain(|v| v.0 != path);
        s.writes
            .push_back((path.into(), Sha256::digest(as_disk_read(text)).into()));
        while s.writes.len() > 512 {
            let Some(i) = s
                .writes
                .iter()
                .position(|v| !s.queued.iter().any(|q| q.1.iter().any(|n| n.0 == v.0)))
            else {
                break;
            };
            s.writes.remove(i);
        }
    }
    pub fn settle(&self, owners: &[&str], timeout: Duration) -> Vec<(String, String)> {
        let (m, c) = &*self.0;
        let (mut s, _) = c
            .wait_timeout_while(m.lock().unwrap(), timeout, |s| {
                owners.iter().any(|o| s.pending.contains_key(*o))
            })
            .unwrap();
        let mut notes = Vec::new();
        for owner in owners {
            if let Some((_, q)) = s
                .queued
                .iter()
                .position(|v| v.0 == *owner)
                .and_then(|i| s.queued.remove(i))
            {
                for (p, n) in q {
                    let digest = s.writes.iter().find(|v| v.0 == p).map(|v| v.1);
                    notes.push((p, n.data, digest));
                }
            }
        }
        drop(s);
        notes
            .into_iter()
            .filter_map(|(p, t, d)| {
                if let Some(d) = d {
                    let bytes = std::fs::read(&p).ok()?;
                    let text = as_disk_read(&String::from_utf8_lossy(&bytes));
                    if Sha256::digest(text)[..] != d {
                        return None;
                    }
                }
                Some((p, t.as_str()?.to_owned()))
            })
            .collect()
    }
}

pub const MAX_OWNERS: usize = 64;
pub const MAX_PER_OWNER: usize = 32;
pub const MAX_WRITTEN: usize = 512;
