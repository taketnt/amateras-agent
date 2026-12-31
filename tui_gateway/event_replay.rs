//! One replay store per authenticated profile and subject. Sequence numbers belong to a session.
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
pub const MAX_EVENTS: usize = 512;
pub const MAX_SESSIONS: usize = 64;
pub const MAX_BYTES: usize = 4 << 20;
pub const PROCESS_BYTES: usize = 64 << 20;
#[derive(Default)]
struct Ring {
    entries: VecDeque<(u64, Value, usize)>,
    bytes: usize,
    latest: u64,
}
pub struct Replay {
    epoch: String,
    rings: BTreeMap<String, Ring>,
    order: VecDeque<String>,
    bytes: usize,
}
impl Replay {
    pub fn new(epoch: &str) -> Result<Self, &'static str> {
        if epoch.trim().is_empty() || epoch.len() > 256 {
            return Err("invalid replay epoch");
        }
        Ok(Self {
            epoch: epoch.into(),
            rings: BTreeMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        })
    }
    pub fn epoch(&self) -> &str {
        &self.epoch
    }
    pub fn forget(&mut self, sid: &str) {
        if let Some(ring) = self.rings.remove(sid) {
            self.bytes -= ring.bytes;
            self.order.retain(|id| id != sid)
        }
    }
    fn evict(&mut self) {
        if let Some(id) = self.order.pop_front() {
            self.forget(&id)
        }
    }
    pub fn record(
        &mut self,
        sid: &str,
        seq: u64,
        event: &str,
        payload: &Value,
    ) -> Result<Value, &'static str> {
        if sid.is_empty()
            || sid.len() > 512
            || event.is_empty()
            || seq == 0
            || self.rings.get(sid).is_some_and(|r| seq <= r.latest)
        {
            return Err("out of order event");
        }
        let frame = json!({"session_id":sid,"seq":seq,"replay_epoch":self.epoch,"type":event,"payload":payload});
        let size = frame.to_string().len();
        if !self.rings.contains_key(sid) && self.rings.len() >= MAX_SESSIONS {
            self.evict()
        }
        self.order.retain(|s| s != sid);
        self.order.push_back(sid.into());
        let ring = self.rings.entry(sid.into()).or_default();
        if seq != ring.latest + 1 || size > MAX_BYTES {
            self.bytes -= ring.bytes;
            ring.entries.clear();
            ring.bytes = 0;
        }
        ring.latest = seq;
        if size <= MAX_BYTES {
            ring.entries.push_back((seq, frame.clone(), size));
            ring.bytes += size;
            self.bytes += size;
            while ring.entries.len() > MAX_EVENTS || ring.bytes > MAX_BYTES {
                if let Some((_, _, n)) = ring.entries.pop_front() {
                    ring.bytes -= n;
                    self.bytes -= n
                }
            }
        }
        while self.bytes > PROCESS_BYTES {
            self.evict()
        }
        Ok(frame)
    }
    pub fn read_since(
        &self,
        sid: &str,
        seen: u64,
        epoch: Option<&str>,
        budget: Option<usize>,
    ) -> Value {
        let ring = self.rings.get(sid);
        let latest = ring.map_or(0, |r| r.latest);
        let gap = epoch.is_some_and(|e| e != self.epoch)
            || seen > latest
            || seen < latest
                && ring
                    .and_then(|r| r.entries.front())
                    .is_none_or(|(seq, _, _)| *seq > seen + 1);
        let mut events = Vec::new();
        let mut bytes = 2;
        let mut last = seen;
        let mut more = false;
        if !gap {
            for (seq, event, size) in ring
                .into_iter()
                .flat_map(|r| &r.entries)
                .filter(|(n, _, _)| *n > seen)
            {
                let next = bytes + *size + usize::from(!events.is_empty());
                if budget.is_some_and(|cap| next > cap) {
                    more = true;
                    break;
                }
                events.push(event);
                bytes = next;
                last = *seq
            }
        }
        json!({"events":events,"latest_seq":latest,"last_sequence":if gap{latest}else{last},"epoch":self.epoch,"replay_epoch":self.epoch,"truncated":gap,"snapshot_required":gap,"count":events.len(),"more":more,"open_requests":[]})
    }
    pub fn stats(&self) -> Value {
        json!({"sessions":self.rings.len(),"events":self.rings.values().map(|r|r.entries.len()).sum::<usize>(),"bytes":self.bytes,"max_per_session":MAX_EVENTS,"max_bytes_per_session":MAX_BYTES,"max_bytes_process":PROCESS_BYTES})
    }
}
