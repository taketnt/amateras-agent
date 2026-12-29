//! Host-provided event-loop detection around synchronous SessionDB calls.
use serde_json::{json, Value};
use std::{collections::HashSet, panic::Location, sync::Mutex};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Warn,
    Raise,
    Record,
}
#[derive(Default)]
struct State {
    mode: Option<Mode>,
    records: Vec<Value>,
    warned: HashSet<String>,
}
#[derive(Default)]
pub struct LoopGuard(Mutex<State>);
impl LoopGuard {
    pub fn install_from_config(&self, cfg: &Value) -> Option<Mode> {
        let mode = match cfg["gateway"]["sessiondb_loop_guard"]
            .as_str()?
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "warn" => Mode::Warn,
            "raise" => Mode::Raise,
            "record" => Mode::Record,
            _ => return None,
        };
        self.0.lock().unwrap().mode = Some(mode);
        Some(mode)
    }
    pub fn uninstall(&self) {
        *self.0.lock().unwrap() = State::default()
    }
    pub fn recorded(&self) -> Vec<Value> {
        self.0.lock().unwrap().records.clone()
    }
    pub fn clear(&self) {
        let mut s = self.0.lock().unwrap();
        s.records.clear();
        s.warned.clear()
    }
    #[track_caller]
    pub fn check(&self, kind: &str, on_loop: bool) -> Result<(), String> {
        if !on_loop {
            return Ok(());
        }
        let mut state = self.0.lock().unwrap();
        let Some(mode) = state.mode else {
            return Ok(());
        };
        let caller = Location::caller();
        let site = format!("{}:{}", caller.file(), caller.line());
        let detail = format!("SessionDB {kind} on the event-loop thread from {site}");
        match mode {
            Mode::Raise => return Err(detail),
            Mode::Warn => {
                if state.warned.insert(site) {
                    drop(state);
                    eprintln!("{detail}")
                }
            }
            Mode::Record => {
                if state.records.len() < 2000 {
                    state.records.push(
                        json!({"kind":kind,"site":site,"thread":std::thread::current().name()}),
                    )
                }
            }
        }
        Ok(())
    }
    #[track_caller]
    pub fn run<T>(
        &self,
        kind: &str,
        on_loop: bool,
        operation: impl FnOnce() -> T,
    ) -> Result<T, String> {
        self.check(kind, on_loop)?;
        Ok(operation())
    }
}
thread_local! {
 static CURRENT:std::cell::RefCell<Option<std::sync::Arc<LoopGuard>>> = const{std::cell::RefCell::new(None)};
}
/// Mark a synchronous event-loop poll. Worker threads inherit no guard.
pub fn on_event_loop<T>(guard: std::sync::Arc<LoopGuard>, poll: impl FnOnce() -> T) -> T {
    struct Reset(Option<std::sync::Arc<LoopGuard>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CURRENT.set(self.0.take())
        }
    }
    let _restore = Reset(CURRENT.replace(Some(guard)));
    poll()
}
#[track_caller]
pub(crate) fn check_current(kind: &str) -> Result<(), String> {
    let guard = CURRENT.with_borrow(Clone::clone);
    if let Some(g) = guard {
        g.check(kind, true)?
    }
    Ok(())
}
