//! Host-mediated Microsoft Store requests, sharing a single monotonic deadline.
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const REQUEST_BUDGET_SECONDS: u64 = 1800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Check,
    Download,
    Install,
}

impl Mode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "check" => Some(Self::Check),
            "download" => Some(Self::Download),
            "install" => Some(Self::Install),
            _ => None,
        }
    }
}

pub enum Poll<T> {
    Pending,
    Completed(T),
    Interrupted,
    Failed,
}

pub trait Operation<T> {
    /// Service pending window messages for at most the supplied interval.
    fn poll(&mut self, interval: Duration) -> Poll<T>;
    fn cancel(&mut self);
}

pub fn wait<T>(op: &mut impl Operation<T>, deadline: Instant) -> Result<T, &'static str> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            op.cancel();
            return Err("Microsoft Store request timed out");
        }
        match op.poll(left.min(Duration::from_millis(50))) {
            Poll::Pending => (),
            Poll::Completed(value) => return Ok(value),
            Poll::Failed => return Err("Microsoft Store request failed"),
            Poll::Interrupted => {
                op.cancel();
                return Err("Microsoft Store request interrupted");
            }
        }
    }
}

pub trait StoreHost {
    type Query: Operation<Vec<String>>;
    type Update: Operation<bool>;
    fn authorize(&self, mode: Mode, packages: &[String], window: Option<usize>) -> bool;
    /// The host owns the STA apartment, OS consent dialog and package handles.
    fn check(&mut self, window: Option<usize>) -> Result<Self::Query, &'static str>;
    fn request(
        &mut self,
        mode: Mode,
        packages: &[String],
        window: usize,
    ) -> Result<Self::Update, &'static str>;
}

pub fn perform(
    host: &mut impl StoreHost,
    mode: Mode,
    window: Option<usize>,
) -> Result<Value, &'static str> {
    let window = window.filter(|w| *w != 0);
    if mode != Mode::Check && window.is_none() {
        return Err("desktop consent window required");
    }
    if !host.authorize(Mode::Check, &[], window) {
        return Err("Store check not authorized");
    }
    let deadline = Instant::now() + Duration::from_secs(REQUEST_BUDGET_SECONDS);
    let mut query = host.check(window).map_err(|_| "Store check unavailable")?;
    let packages = wait(&mut query, deadline)?;
    let mut report = json!({"available":!packages.is_empty(),"packages":packages,"ok":true});
    if mode == Mode::Check || packages.is_empty() {
        return Ok(report);
    }
    if !host.authorize(mode, &packages, window) {
        return Err("Store change not authorized");
    }
    if Instant::now() >= deadline {
        return Err("Store request timed out");
    }
    let mut operation = host
        .request(mode, &packages, window.ok_or("missing consent window")?)
        .map_err(|_| "Store update unavailable")?;
    if !wait(&mut operation, deadline)? {
        report["ok"] = json!(false);
        report["error"] = json!("Microsoft Store operation did not complete");
    }
    Ok(report)
}

pub fn execute(host: &mut impl StoreHost, mode: Mode, window: Option<usize>) -> (i32, Value) {
    let result = perform(host, mode, window)
        .unwrap_or_else(|e| json!({"available":null,"ok":false,"error":e}));
    let code = if result["ok"] != true {
        1
    } else if mode == Mode::Check && result["available"] == true {
        2
    } else {
        0
    };
    (code, result)
}

crate::native::inputs::required! {
    Result {
        available,
        ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(bool);
    impl Operation<()> for Fake {
        fn poll(&mut self, _: Duration) -> Poll<()> {
            Poll::Interrupted
        }
        fn cancel(&mut self) {
            self.0 = true;
        }
    }

    #[test]
    fn interruption_cancels_pending_request() {
        let mut op = Fake(false);
        assert!(wait(&mut op, Instant::now() + Duration::from_secs(10)).is_err());
        assert!(op.0);
    }

    #[test]
    fn exhausted_deadline_cancels_before_poll() {
        let mut op = Fake(false);
        assert!(wait(&mut op, Instant::now())
            .unwrap_err()
            .contains("timed out"));
        assert!(op.0);
        assert!(Mode::parse("upgrade").is_none());
    }
}
