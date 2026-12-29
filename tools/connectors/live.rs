//! One open operation per canonical profile key and session. A stale handle cannot close a replacement.
use super::operation::ConnectionOperation;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
pub type Handle = Arc<Mutex<ConnectionOperation>>;
type Key = (String, String);
#[derive(Default)]
pub struct LiveOperations {
    entries: Mutex<BTreeMap<Key, Handle>>,
}
impl LiveOperations {
    pub fn open(&self, operation: ConnectionOperation) -> Result<Handle, &'static str> {
        if operation.profile().is_empty()
            || operation.session().is_empty()
            || operation.id().is_empty()
            || operation.settled()
        {
            return Err("invalid operation");
        }
        let key = (
            operation.profile().to_owned(),
            operation.session().to_owned(),
        );
        let mut map = self
            .entries
            .lock()
            .map_err(|_| "live operation registry unavailable")?;
        for ((profile, session), handle) in map.iter() {
            if profile != &key.0 {
                continue;
            }
            let op = handle.try_lock().map_err(|_| "operation busy")?;
            if op.id() == operation.id() || (session == &key.1 && !op.settled()) {
                return Err("operation already open");
            }
        }
        let live = Arc::new(Mutex::new(operation));
        map.insert(key, live.clone());
        Ok(live)
    }
    fn handle(&self, profile: &str, session: &str) -> Option<Handle> {
        self.entries
            .lock()
            .ok()?
            .get(&(profile.to_owned(), session.to_owned()))
            .cloned()
    }
    pub fn current(&self, profile: &str, session: &str) -> Option<Handle> {
        let h = self.handle(profile, session)?;
        let live = !h.lock().ok()?.settled();
        live.then_some(h)
    }
    pub fn get(&self, profile: &str, session: &str, id: &str) -> Option<Handle> {
        let h = self.handle(profile, session)?;
        let found = h.lock().ok()?.id() == id;
        found.then_some(h)
    }
    fn find(
        &self,
        profile: &str,
        predicate: impl Fn(&ConnectionOperation) -> bool,
    ) -> Option<Handle> {
        let handles = self
            .entries
            .lock()
            .ok()?
            .iter()
            .filter(|((p, _), _)| p == profile)
            .map(|(_, h)| h.clone())
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .find(|h| h.lock().is_ok_and(|op| !op.settled() && predicate(&op)))
    }
    pub fn get_by_op_id(&self, profile: &str, id: &str) -> Option<Handle> {
        self.find(profile, |op| op.id() == id)
    }
    pub fn find_target(
        &self,
        profile: &str,
        name: &str,
        alias: Option<&str>,
        repair_id: Option<&str>,
    ) -> Option<Handle> {
        self.find(profile, |op| {
            op.target(name).is_some_and(|t| {
                t.kind == "connector"
                    && t.alias.as_deref() == alias
                    && t.repair_id.as_deref() == repair_id
            })
        })
    }
    pub fn close(&self, handle: &Handle) -> bool {
        let Ok(mut map) = self.entries.lock() else {
            return false;
        };
        let before = map.len();
        map.retain(|_, h| !Arc::ptr_eq(handle, h));
        map.len() != before
    }
}
#[test]
fn profile_and_handle_identity() {
    use super::{contract::SettleReason, operation::Target};
    let create = |id: &str, profile: &str| {
        ConnectionOperation::new(
            id,
            vec![Target::new("docs", "connector", "connect")],
            "s",
            profile,
            0.,
        )
        .unwrap()
    };
    let store = LiveOperations::default();
    let old = store.open(create("a", "p")).unwrap();
    assert!(store.open(create("b", "p")).is_err());
    let _other = store.open(create("a", "q")).unwrap();
    old.lock().unwrap().settle(SettleReason::Interrupt, 1.);
    let new = store.open(create("b", "p")).unwrap();
    assert!(!store.close(&old));
    assert!(store.close(&new));
}
